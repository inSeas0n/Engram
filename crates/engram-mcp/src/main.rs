use engram_core::{sha256_hex, Note, Proposal, ProposalKind, ProposalStatus, VaultError, VaultStore};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap};
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

const DEFAULT_PROTOCOL_VERSION: &str = "2025-03-26";
const SERVER_NAME: &str = "engram";
const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");
const MAX_INLINE_BYTES: usize = 8_800;
const MAX_NOTE_WORKSPACE_JSON_BYTES: usize = 256;
const MAX_NOTE_TITLE_JSON_BYTES: usize = 512;
const MAX_NOTE_FILE_PATH_JSON_BYTES: usize = 512;
const MAX_NOTE_TIMESTAMP_JSON_BYTES: usize = 128;
const MAX_SEARCH_LIMIT: usize = 50;
const MAX_LIST_LIMIT: usize = 50;
const MAX_PROPOSALS_IN_READ_BYTES: usize = 2_400;
const MAX_ECHOED_QUERY_JSON_BYTES: usize = 512;
const MCP_APP_RESOURCE_URI: &str = "ui://engram/whispers.html";
const MCP_APP_MIME_TYPE: &str = "text/html;profile=mcp-app";
const MCP_APP_HTML: &str = include_str!("../assets/whispers.html");
const MAX_MCP_APP_HTML_BYTES: usize = 512 * 1024;
const _: () = assert!(!MCP_APP_HTML.is_empty() && MCP_APP_HTML.len() <= MAX_MCP_APP_HTML_BYTES);
const MAX_OPEN_PANE_BYTES: usize = 4_096;
const MAX_APP_SNAPSHOT_BYTES: usize = 256 * 1024;
const MAX_APP_NOTE_BODY_BYTES: usize = 64 * 1024;
const MAX_CLI_LIST_LIVE_BODY_BYTES: usize = 32 * 1024;
const MAX_APP_PROPOSALS_PER_LIST: usize = 50;
const MAX_APP_TASKS_PER_LIST: usize = 60;
const MAX_TASK_TEXT_BYTES: usize = 600;
const WALL5_NOT_LIVE_ERR: &str = "Note not found or not Live.";

fn mcp_app_ui_meta() -> Value {
    json!({
        "ui": {
            "prefersBorder": false,
            "csp": {
                "connectDomains": [],
                "resourceDomains": [],
                "frameDomains": [],
                "baseUriDomains": []
            }
        }
    })
}

const SOURCE_HASH: &str = env!("ENGRAM_MCP_SOURCE_HASH");
const SOURCE_HASH_MARKER_PREFIX: &str = "CONNECTOME_SOURCE_HASH=engram-mcp:";
const SOURCE_HASH_MARKER: &str = concat!(
    "CONNECTOME_SOURCE_HASH=engram-mcp:",
    env!("ENGRAM_MCP_SOURCE_HASH"),
    "\0"
);

fn embedded_source_hash() -> &'static str {
    let marker = std::hint::black_box(SOURCE_HASH_MARKER);
    marker
        .strip_prefix(SOURCE_HASH_MARKER_PREFIX)
        .and_then(|s| s.strip_suffix('\0'))
        .unwrap_or(SOURCE_HASH)
}

fn build_doctor_json(store: &VaultStore) -> Value {
    json!({
        "ok": true,
        "readonly": true,
        "name": format!("{SERVER_NAME}-mcp"),
        "version": SERVER_VERSION,
        "source_hash": embedded_source_hash(),
        "core_source_hash": engram_core::CORE_SOURCE_HASH,
        "protocolVersion": DEFAULT_PROTOCOL_VERSION,
        "vault": store.root().to_string_lossy(),
    })
}

fn format_version_line() -> String {
    format!("{SERVER_NAME}-mcp {SERVER_VERSION}")
}

fn main() {
    let cli_args: Vec<String> = std::env::args().skip(1).collect();
    let top_flags = scan_top_level_flags(&cli_args);
    if top_flags.show_version {
        println!("{}", format_version_line());
        return;
    }

    let vault_dir = top_flags.vault_dir;
    let is_cli = top_flags.is_cli;
    if is_cli {
        if let Err(err) = parse_cli_args(&cli_args) {
            eprintln!("[engram-mcp --cli] {err}");
            std::process::exit(2);
        }
        if is_cli_readonly_command(&cli_args) {
            let ro_store = match vault_dir {
                Some(path) => VaultStore::open_readonly(path),
                None => VaultStore::open_default_readonly(),
            };
            let code = run_cli_mode(&ro_store, &cli_args);
            std::process::exit(code);
        }
    }

    let store = match vault_dir {
        Some(path) => VaultStore::open(path),
        None => VaultStore::open_default(),
    };

    let store = match store {
        Ok(s) => s,
        Err(err) => {
            eprintln!("[engram-mcp] failed to open vault: {err}");
            std::process::exit(1);
        }
    };

    if is_cli {
        let code = run_cli_mode(&store, &cli_args);
        std::process::exit(code);
    }

    let stdin = io::stdin();
    let mut stdout = io::stdout();

    for line in stdin.lock().lines() {
        let line = match line {
            Ok(l) => l,
            Err(err) => {
                eprintln!("[engram-mcp] stdin read error: {err}");
                break;
            }
        };

        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let req: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(err) => {
                let resp = jsonrpc_error(Value::Null, -32700, &format!("Parse error: {err}"));
                let _ = write_response(&mut stdout, &resp);
                continue;
            }
        };

        if let Some(resp) = handle_request(&store, &req) {
            if let Err(err) = write_response(&mut stdout, &resp) {
                eprintln!("[engram-mcp] stdout write error: {err}");
                break;
            }
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct TopLevelFlags {
    show_version: bool,
    is_cli: bool,
    vault_dir: Option<PathBuf>,
}

fn cli_flag_takes_separate_value(arg: &str) -> bool {
    matches!(
        arg,
        "--vault"
            | "--workspace"
            | "--note-id"
            | "--kind"
            | "--author"
            | "--content"
            | "--ref-tags"
            | "--ref-tag"
    )
}

/// Option-value-aware top-level CLI flag scanner. Skips value tokens following
/// value-taking options (e.g. `--content "--version"` or `--author "--vault=/bad"`)
/// so user/agent payloads can never hijack `--version`, `--cli`, or `--vault`.
fn scan_top_level_flags(args: &[String]) -> TopLevelFlags {
    let mut out = TopLevelFlags::default();
    let mut i = 0usize;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "--version" || arg == "-V" {
            out.show_version = true;
        } else if arg == "--cli" {
            out.is_cli = true;
        } else if let Some(val) = arg.strip_prefix("--vault=") {
            if out.vault_dir.is_none() && !val.trim().is_empty() {
                out.vault_dir = Some(PathBuf::from(val.trim()));
            }
        } else if arg == "--vault" {
            if let Some(val) = args.get(i + 1) {
                if out.vault_dir.is_none() && !val.trim().is_empty() {
                    out.vault_dir = Some(PathBuf::from(val.trim()));
                }
                i += 1;
            }
        } else if cli_flag_takes_separate_value(arg) && i + 1 < args.len() {
            i += 1;
        }
        i += 1;
    }
    out
}

fn parse_proposal_kind_cli(raw: &str) -> Result<ProposalKind, String> {
    ProposalKind::parse_strict(raw).ok_or_else(|| {
        format!(
            "Invalid --kind '{}'. Expected: insight, task, link, cleanup, title.",
            raw.trim()
        )
    })
}

/// Safe Rust-owned CLI proposal bridge (`engram-mcp.exe --cli propose ...`).
/// Strictly enforces Wall 5 (`● Live` only) atomically inside `VaultStore::add_proposal`'s
/// IMMEDIATE transaction, skipping cleanly when no matching Live note exists without ever
/// touching private Local notes.
fn execute_cli_propose(
    store: &VaultStore,
    workspace: Option<&str>,
    note_id: Option<&str>,
    kind_str: &str,
    author: &str,
    content: &str,
) -> Result<Value, String> {
    let kind = parse_proposal_kind_cli(kind_str)?;
    let trimmed_content = content.trim();
    if trimmed_content.is_empty() {
        return Err("Missing non-empty --content".to_string());
    }
    let eff_author = if author.trim().is_empty() {
        "Connectome"
    } else {
        author.trim()
    };

    if let Some(nid) = note_id.map(str::trim).filter(|s| !s.is_empty()) {
        return match store.add_proposal(nid, eff_author, kind, trimmed_content) {
            Ok(proposal) if proposal.status == ProposalStatus::Dismissed => Ok(json!({
                "queued": false,
                "skipped": true,
                "reason": "dismissed_cooldown_7d",
                "note_id": nid,
                "proposal": proposal
            })),
            Ok(proposal) => Ok(json!({
                "queued": true,
                "skipped": false,
                "note_id": nid,
                "proposal": proposal
            })),
            Err(VaultError::NoteNotLive(_)) | Err(VaultError::NoteNotFound(_)) => Ok(json!({
                "queued": false,
                "skipped": true,
                "reason": "note_not_found_or_not_live",
                "note_id": nid
            })),
            Err(VaultError::InvalidId(_)) if store.note_path(nid).is_ok() => Ok(json!({
                "queued": false,
                "skipped": true,
                "reason": "note_not_found_or_not_live",
                "note_id": nid
            })),
            Err(e) => Err(format!("add_proposal failed: {e}")),
        };
    }

    let ws_filter = workspace.map(str::trim).filter(|s| !s.is_empty());
    let live_notes = store
        .list_notes(ws_filter, true)
        .map_err(|e| format!("list_notes failed: {e}"))?;
    for candidate in live_notes {
        match store.add_proposal(&candidate.id, eff_author, kind, trimmed_content) {
            Ok(proposal) if proposal.status == ProposalStatus::Dismissed => {
                return Ok(json!({
                    "queued": false,
                    "skipped": true,
                    "reason": "dismissed_cooldown_7d",
                    "note_id": candidate.id,
                    "proposal": proposal
                }));
            }
            Ok(proposal) => {
                return Ok(json!({
                    "queued": true,
                    "skipped": false,
                    "note_id": candidate.id,
                    "proposal": proposal
                }));
            }
            Err(VaultError::NoteNotLive(_)) | Err(VaultError::NoteNotFound(_)) => {
                // Candidate transitioned to Local or was deleted concurrently; try next Live note.
                continue;
            }
            Err(VaultError::InvalidId(_)) if store.note_path(&candidate.id).is_ok() => {
                // Candidate's frontmatter ID diverged concurrently; try next Live note.
                continue;
            }
            Err(e) => return Err(format!("add_proposal failed: {e}")),
        }
    }

    Ok(json!({
        "queued": false,
        "skipped": true,
        "reason": "no_matching_live_note",
        "workspace": ws_filter
    }))
}

#[derive(Debug, Default)]
struct ParsedCliArgs {
    subcmd: String,
    workspace: Option<String>,
    note_id: Option<String>,
    kind: String,
    author: String,
    content: String,
    ref_tags: Vec<String>,
    include_body: bool,
}

fn parse_cli_args(args: &[String]) -> Result<ParsedCliArgs, String> {
    let mut parsed = ParsedCliArgs {
        kind: "insight".to_string(),
        author: "Connectome".to_string(),
        ..Default::default()
    };

    let mut i = 0usize;
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "--cli" => {}
            "--vault" => {
                i += 1;
                if args.get(i).is_none() {
                    return Err("Missing value for flag '--vault'".to_string());
                }
            }
            _ if a.starts_with("--vault=") => {}
            "--workspace" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    return Err("Missing value for flag '--workspace'".to_string());
                };
                parsed.workspace = Some(v.clone());
            }
            _ if a.starts_with("--workspace=") => {
                parsed.workspace = Some(a.trim_start_matches("--workspace=").to_string());
            }
            "--note-id" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    return Err("Missing value for flag '--note-id'".to_string());
                };
                parsed.note_id = Some(v.clone());
            }
            _ if a.starts_with("--note-id=") => {
                parsed.note_id = Some(a.trim_start_matches("--note-id=").to_string());
            }
            "--kind" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    return Err("Missing value for flag '--kind'".to_string());
                };
                parsed.kind = v.clone();
            }
            _ if a.starts_with("--kind=") => {
                parsed.kind = a.trim_start_matches("--kind=").to_string();
            }
            "--author" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    return Err("Missing value for flag '--author'".to_string());
                };
                parsed.author = v.clone();
            }
            _ if a.starts_with("--author=") => {
                parsed.author = a.trim_start_matches("--author=").to_string();
            }
            "--content" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    return Err("Missing value for flag '--content'".to_string());
                };
                parsed.content = v.clone();
            }
            _ if a.starts_with("--content=") => {
                parsed.content = a.trim_start_matches("--content=").to_string();
            }
            "--ref-tags" | "--ref-tag" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    return Err(format!("Missing value for flag '{a}'"));
                };
                push_ref_tags_csv(&mut parsed.ref_tags, v);
            }
            _ if a.starts_with("--ref-tags=") => {
                push_ref_tags_csv(&mut parsed.ref_tags, a.trim_start_matches("--ref-tags="));
            }
            _ if a.starts_with("--ref-tag=") => {
                push_ref_tags_csv(&mut parsed.ref_tags, a.trim_start_matches("--ref-tag="));
            }
            "--include-body" => {
                parsed.include_body = true;
            }
            _ if a.starts_with("--include-body=") => {
                let raw = a.trim_start_matches("--include-body=").trim();
                match raw.to_ascii_lowercase().as_str() {
                    "true" | "1" | "yes" => parsed.include_body = true,
                    "false" | "0" | "no" => parsed.include_body = false,
                    _ => {
                        return Err(format!(
                            "Invalid value '{raw}' for flag '--include-body' (expected true|false|1|0)"
                        ));
                    }
                }
            }
            other if other.starts_with('-') => {
                return Err(format!("Unknown CLI flag '{other}'"));
            }
            other if parsed.subcmd.is_empty() => {
                parsed.subcmd = other.to_ascii_lowercase();
            }
            extra => {
                return Err(format!("Unexpected positional CLI argument '{extra}'"));
            }
        }
        i += 1;
    }

    Ok(parsed)
}

fn is_cli_readonly_command(args: &[String]) -> bool {
    match parse_cli_args(args) {
        Ok(parsed) => matches!(
            parsed.subcmd.as_str(),
            "status" | "list-live" | "list_live" | "doctor"
        ),
        Err(_) => false,
    }
}

fn push_ref_tags_csv(dest: &mut Vec<String>, raw: &str) {
    for part in raw.split(',') {
        let trimmed = part.trim();
        if !trimmed.is_empty() {
            dest.push(trimmed.to_string());
        }
    }
}

/// Strictly read-only, Wall-5-safe CLI status lookup (`engram-mcp --cli status --ref-tags ...`).
/// Maps each requested `ref_tag` -> `{status, proposal_id?, updated_at?}` strictly across
/// currently Live notes, reporting identical `{"status":"not_found"}` for Private/non-Live
/// notes and missing ref-tags while performing zero SQLite writes.
fn execute_cli_status(store: &VaultStore, ref_tags: &[String]) -> Result<Value, String> {
    let statuses = store
        .lookup_live_ref_tag_statuses(ref_tags)
        .map_err(|e| format!("lookup_live_ref_tag_statuses failed: {e}"))?;
    Ok(json!({
        "ok": true,
        "statuses": statuses
    }))
}

/// Authoritative Wall-5 CLI listing of active Live notes (`engram-mcp --cli list-live`).
/// Delegates strictly to `VaultStore::list_live_full_notes_readonly` (`Note::is_live_now()`),
/// performing 0 writes, 0 WAL mutations, and 0 directory creations while excluding Private
/// (`live: false`) and expired `live_until` notes with zero existence leakage and capping
/// per-note `--include-body` payloads at 32 KiB UTF-8.
fn execute_cli_list_live(
    store: &VaultStore,
    workspace: Option<&str>,
    include_body: bool,
) -> Result<Value, String> {
    let ws_filter = workspace.map(str::trim).filter(|s| !s.is_empty());
    let live_notes = store
        .list_live_full_notes_readonly(ws_filter)
        .map_err(|e| format!("list_live_full_notes_readonly failed: {e}"))?;

    let mut notes_json: Vec<Value> = Vec::with_capacity(live_notes.len());
    for note in live_notes {
        if !note.is_live_now() {
            continue;
        }
        let tags = extract_note_tags(&note.body, 16);
        let tasks: Vec<Value> = extract_open_markdown_tasks(&note.body)
            .into_iter()
            .take(MAX_APP_TASKS_PER_LIST)
            .map(|t| {
                json!({
                    "line": t.line_number,
                    "text": t.text,
                    "hash": t.hash,
                    "stage": t.stage,
                    "priority": t.priority,
                })
            })
            .collect();

        let mut item = json!({
            "id": note.id,
            "title": note.title,
            "workspace": note.workspace,
            "pinned": note.pinned,
            "live_until": note.live_until,
            "updated_utc": note.updated,
            "tags": tags,
            "tasks": tasks,
        });
        if include_body {
            let cut = snap_utf8_floor(&note.body, MAX_CLI_LIST_LIVE_BODY_BYTES);
            if let Some(obj) = item.as_object_mut() {
                obj.insert(
                    "body".to_string(),
                    Value::String(note.body[..cut].to_string()),
                );
                if cut < note.body.len() {
                    obj.insert("body_truncated".to_string(), Value::Bool(true));
                }
            }
        }
        notes_json.push(item);
    }

    Ok(json!({
        "ok": true,
        "readonly": true,
        "vault": store.root().to_string_lossy(),
        "count": notes_json.len(),
        "notes": notes_json,
    }))
}

fn run_cli_mode(store: &VaultStore, args: &[String]) -> i32 {
    let parsed = match parse_cli_args(args) {
        Ok(p) => p,
        Err(err) => {
            eprintln!("[engram-mcp --cli] {err}");
            return 2;
        }
    };

    match parsed.subcmd.as_str() {
        "doctor" => {
            let info = build_doctor_json(store);
            println!("{}", serialize_compact(&info));
            0
        }
        "list-live" | "list_live" => {
            match execute_cli_list_live(store, parsed.workspace.as_deref(), parsed.include_body) {
                Ok(val) => {
                    println!("{}", serialize_compact(&val));
                    0
                }
                Err(err) => {
                    eprintln!("[engram-mcp --cli list-live] {err}");
                    1
                }
            }
        }
        "status" => match execute_cli_status(store, &parsed.ref_tags) {
            Ok(val) => {
                println!("{}", serialize_compact(&val));
                0
            }
            Err(err) => {
                eprintln!("[engram-mcp --cli status] {err}");
                1
            }
        },
        "propose" => match execute_cli_propose(
            store,
            parsed.workspace.as_deref(),
            parsed.note_id.as_deref(),
            &parsed.kind,
            &parsed.author,
            &parsed.content,
        ) {
            Ok(val) => {
                println!("{}", serialize_compact(&val));
                0
            }
            Err(err) => {
                eprintln!("[engram-mcp --cli propose] {err}");
                1
            }
        },
        _ => {
            eprintln!("Usage: engram-mcp [--version] | --cli doctor [--vault <dir>] | --cli list-live [--vault <dir>] [--workspace <ws>] [--include-body] | --cli status [--vault <dir>] --ref-tags <tag1,tag2,...> | --cli propose [--vault <dir>] [--workspace <ws>] [--note-id <id>] [--kind insight|task|link|cleanup|title] [--author <name>] --content <text>");
            2
        }
    }
}

fn extract_note_tags(body: &str, max_tags: usize) -> Vec<String> {
    let mut tags: Vec<String> = Vec::new();
    for tok in body.split_whitespace() {
        let cleaned = tok.trim_matches(|c: char| matches!(c, ',' | '.' | ';' | ':' | ')' | '(' | ']' | '['));
        if let Some(rest) = cleaned.strip_prefix('#') {
            if !rest.is_empty()
                && !rest.starts_with('#')
                && rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            {
                let low = format!("#{}", rest.to_ascii_lowercase());
                if !tags.contains(&low) {
                    tags.push(low);
                    if tags.len() >= max_tags {
                        break;
                    }
                }
            }
        }
    }
    tags
}

fn extract_ribbon_tags(body: &str) -> String {
    let tags = extract_note_tags(body, 4);
    if tags.is_empty() {
        "-".to_string()
    } else {
        tags.join(" ")
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedMarkdownTask {
    line_number: usize,
    text: String,
    hash: String,
    stage: &'static str,
    priority: Option<u8>,
}

fn parse_task_stage_and_priority(raw_text: &str) -> (&'static str, Option<u8>, String) {
    let mut stage: &'static str = "untagged";
    let mut priority: Option<u8> = None;
    let mut core_tokens: Vec<String> = Vec::new();

    for token in raw_text.split_whitespace() {
        let trimmed_punct = token.trim_end_matches(['.', ',', ';', ':', '!', '?']);
        let low = trimmed_punct.to_ascii_lowercase();

        if low == "#needle" {
            if stage == "untagged" {
                stage = "needle";
            }
            continue;
        }
        if low == "#implement" {
            if stage == "untagged" {
                stage = "implement";
            }
            continue;
        }
        if low == "#certify" {
            if stage == "untagged" {
                stage = "certify";
            }
            continue;
        }
        if low == "#p0" || low == "[p0]" {
            priority = Some(0);
            continue;
        }
        if low == "#p1" || low == "[p1]" {
            priority = Some(priority.map_or(1, |cur| cur.min(1)));
            continue;
        }
        if low == "#p2" || low == "[p2]" {
            priority = Some(priority.map_or(2, |cur| cur.min(2)));
            continue;
        }

        // Also support compact bracket directives like [P0|needle] or [P1/implement]
        if low.starts_with('[') && low.ends_with(']') && low.len() > 2 {
            let inner = &low[1..low.len() - 1];
            let parts: Vec<&str> = inner
                .split(['|', '/', ','])
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect();
            if !parts.is_empty()
                && parts
                    .iter()
                    .all(|p| matches!(*p, "p0" | "p1" | "p2" | "needle" | "implement" | "certify"))
            {
                for part in parts {
                    match part {
                        "p0" => priority = Some(0),
                        "p1" => priority = Some(priority.map_or(1, |cur| cur.min(1))),
                        "p2" => priority = Some(priority.map_or(2, |cur| cur.min(2))),
                        "needle" if stage == "untagged" => stage = "needle",
                        "implement" if stage == "untagged" => stage = "implement",
                        "certify" if stage == "untagged" => stage = "certify",
                        _ => {}
                    }
                }
                continue;
            }
        }

        core_tokens.push(token.to_ascii_lowercase());
    }

    let canonical = if core_tokens.is_empty() {
        raw_text
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_ascii_lowercase()
    } else {
        core_tokens.join(" ")
    };
    let full_hex = sha256_hex(canonical.as_bytes());
    let short_hash = full_hex[..8.min(full_hex.len())].to_string();
    (stage, priority, short_hash)
}

/// Returns the opening backtick fence run length (`>= 3`) per CommonMark §4.5
/// (no backticks permitted in the info string, so single-line inline code spans
/// like ```` ```a``b``` ```` do NOT open a fenced code block).
fn opening_backtick_fence_len(line: &str) -> Option<usize> {
    let trimmed = line.trim_start();
    let ticks = trimmed.bytes().take_while(|&b| b == b'`').count();
    if ticks < 3 {
        return None;
    }
    if trimmed.as_bytes()[ticks..].contains(&b'`') {
        return None;
    }
    Some(ticks)
}

/// Returns `true` if `line` closes an active backtick fence of length `open_len`
/// (`>= open_len` leading backticks followed solely by optional whitespace).
fn is_closing_backtick_fence(line: &str, open_len: usize) -> bool {
    let trimmed = line.trim_start();
    let ticks = trimmed.bytes().take_while(|&b| b == b'`').count();
    ticks >= open_len && trimmed[ticks..].trim().is_empty()
}

fn extract_open_markdown_tasks(body: &str) -> Vec<ParsedMarkdownTask> {
    let mut out = Vec::new();
    let mut open_fence_len: Option<usize> = None;
    for (idx, line) in body.lines().enumerate() {
        if let Some(open_len) = open_fence_len {
            if is_closing_backtick_fence(line, open_len) {
                open_fence_len = None;
            }
            continue;
        }
        if let Some(ticks) = opening_backtick_fence_len(line) {
            open_fence_len = Some(ticks);
            continue;
        }
        let trimmed = line.trim_start();
        let rest = trimmed
            .strip_prefix("- [ ] ")
            .or_else(|| trimmed.strip_prefix("* [ ] "));
        if let Some(raw) = rest {
            let clean = raw.trim();
            if clean.is_empty() {
                continue;
            }
            let (stage, priority, hash) = parse_task_stage_and_priority(clean);
            let cut = snap_utf8_floor(clean, MAX_TASK_TEXT_BYTES);
            let text = if cut < clean.len() {
                format!("{}…", &clean[..cut])
            } else {
                clean.to_string()
            };
            out.push(ParsedMarkdownTask {
                line_number: idx + 1,
                text,
                hash,
                stage,
                priority,
            });
        }
    }
    out
}

fn count_open_markdown_tasks(body: &str) -> usize {
    extract_open_markdown_tasks(body).len()
}

fn contains_hash_marker(haystack_lower: &str, prefix: &str, hash: &str) -> bool {
    let needle = format!("{prefix}{hash}");
    let mut start = 0;
    while let Some(pos) = haystack_lower[start..].find(&needle) {
        let abs = start + pos;
        let after = abs + needle.len();
        let boundary_ok = haystack_lower[after..]
            .chars()
            .next()
            .is_none_or(|c| !c.is_ascii_hexdigit());
        if boundary_ok {
            return true;
        }
        start = abs + needle.len();
    }
    false
}

fn proposal_status_rank(status: ProposalStatus) -> u8 {
    match status {
        ProposalStatus::Pending => 3,
        ProposalStatus::Accepted => 2,
        ProposalStatus::Dismissed => 1,
    }
}

fn proposal_status_str(status: ProposalStatus) -> &'static str {
    match status {
        ProposalStatus::Pending => "pending",
        ProposalStatus::Accepted => "accepted",
        ProposalStatus::Dismissed => "dismissed",
    }
}

type TaskProposalMatch = Option<(&'static str, String)>;

fn match_task_proposals(
    hash: &str,
    proposals: &[Proposal],
) -> (TaskProposalMatch, TaskProposalMatch) {
    let mut best_needle: Option<(u8, &str, &'static str, String)> = None;
    let mut best_run: Option<(u8, &str, &'static str, String)> = None;

    for p in proposals {
        let hay = format!("{} {}", p.source, p.content).to_ascii_lowercase();
        let rank = proposal_status_rank(p.status);
        let st = proposal_status_str(p.status);

        if contains_hash_marker(&hay, "needle:", hash) {
            let replace = match &best_needle {
                None => true,
                Some((r, created, _, _)) => (rank, p.created.as_str()) > (*r, *created),
            };
            if replace {
                best_needle = Some((rank, p.created.as_str(), st, p.id.clone()));
            }
        }
        if contains_hash_marker(&hay, "run:", hash) {
            let replace = match &best_run {
                None => true,
                Some((r, created, _, _)) => (rank, p.created.as_str()) > (*r, *created),
            };
            if replace {
                best_run = Some((rank, p.created.as_str(), st, p.id.clone()));
            }
        }
    }

    (
        best_needle.map(|(_, _, st, id)| (st, id)),
        best_run.map(|(_, _, st, id)| (st, id)),
    )
}

fn stage_sort_rank(stage: &str) -> u8 {
    match stage {
        "implement" => 0,
        "certify" => 1,
        "needle" => 2,
        _ => 3,
    }
}

fn sanitize_ribbon_cell(raw: &str, max_chars: usize) -> String {
    let collapsed: String = raw
        .replace('|', "/")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut out = String::new();
    for (idx, ch) in collapsed.chars().enumerate() {
        if idx >= max_chars {
            out.push_str("...");
            break;
        }
        out.push(ch);
    }
    out
}

fn render_engram_ribbon(notes: &[Note]) -> String {
    let mut md = String::from("id | title | workspace | tags | open_tasks | pending_whispers\n");
    if notes.is_empty() {
        md.push_str("_No notes are currently toggled Live in Engram._\n");
        return md;
    }
    for note in notes {
        let title = sanitize_ribbon_cell(&note.title, 48);
        let ws = sanitize_ribbon_cell(note.workspace.as_deref().unwrap_or("global"), 24);
        let tags = extract_ribbon_tags(&note.body);
        let open_tasks = count_open_markdown_tasks(&note.body);
        md.push_str(&format!(
            "{} | {} | {} | {} | {} | {}\n",
            note.id, title, ws, tags, open_tasks, note.pending_proposals
        ));
    }
    md
}

fn write_response(out: &mut impl Write, payload: &Value) -> io::Result<()> {
    let encoded = serde_json::to_string(payload).unwrap_or_else(|_| "{}".to_string());
    out.write_all(encoded.as_bytes())?;
    out.write_all(b"\n")?;
    out.flush()
}

fn handle_request(store: &VaultStore, req: &Value) -> Option<Value> {
    let method = req.get("method").and_then(Value::as_str).unwrap_or("");
    let id = req.get("id").cloned();

    if id.is_none() || method.starts_with("notifications/") {
        return None;
    }
    let id = id.unwrap_or(Value::Null);
    let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

    let result = match method {
        "initialize" => Ok(handle_initialize(&params)),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(handle_tools_list()),
        "tools/call" => handle_tools_call(store, &params),
        "resources/list" => handle_resources_list(store, &params),
        "resources/read" => handle_resources_read(store, &params),
        _ => Err((-32601, format!("Method not found: {method}"))),
    };

    Some(match result {
        Ok(res) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": res
        }),
        Err((code, msg)) => jsonrpc_error(id, code, &msg),
    })
}

fn jsonrpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message
        }
    })
}

fn handle_initialize(params: &Value) -> Value {
    let client_version = params
        .get("protocolVersion")
        .and_then(Value::as_str)
        .filter(|v| !v.is_empty())
        .unwrap_or(DEFAULT_PROTOCOL_VERSION);

    json!({
        "protocolVersion": client_version,
        "capabilities": {
            "tools": { "listChanged": false },
            "resources": { "subscribe": false, "listChanged": false }
        },
        "serverInfo": {
            "name": SERVER_NAME,
            "version": SERVER_VERSION
        },
        "instructions": "Engram working-memory scratchpad bridge. Strictly Live-only (persistent Live or active ephemeral live_until): read notes with engram_list_live / engram_read / engram_search, and submit non-destructive margin whispers via engram_propose_block without overwriting user prose."
    })
}

fn handle_tools_list() -> Value {
    json!({
        "tools": [
            {
                "name": "engram_list_live",
                "description": "List notes currently active Live in Engram (persistent Live or unexpired live_until), optionally filtered by workspace. Strictly excludes private Local notes; responses are capped at 8,800 UTF-8 bytes with offset pagination.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "workspace": {
                            "type": "string",
                            "description": "Optional workspace tag to filter notes by."
                        },
                        "include_body": {
                            "type": "boolean",
                            "description": "When true, include Markdown body for each live note (defaults to false for compact listing)."
                        },
                        "offset": {
                            "type": "integer",
                            "minimum": 0,
                            "description": "Zero-based pagination offset (default: 0)."
                        },
                        "limit": {
                            "type": "integer",
                            "minimum": 1,
                            "maximum": 50,
                            "description": "Maximum notes to return per page (default: 50)."
                        }
                    },
                    "additionalProperties": false
                },
                "annotations": {
                    "readOnlyHint": true,
                    "destructiveHint": false,
                    "idempotentHint": true,
                    "openWorldHint": false
                }
            },
            {
                "name": "engram_search",
                "description": "Instant SQLite FTS5 search strictly across currently Live Engram notes (persistent Live or unexpired live_until). Title matches outrank workspace and body matches; responses are capped at 8,800 UTF-8 bytes with offset pagination.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "query": {
                            "type": "string",
                            "description": "Search keywords or punctuated code identifiers (e.g. session.ts:84, api_client.py)."
                        },
                        "workspace": {
                            "type": "string",
                            "description": "Optional workspace tag filter."
                        },
                        "limit": {
                            "type": "integer",
                            "minimum": 1,
                            "maximum": 50,
                            "description": "Max results to return (default: 10, clamped to 1..=50)."
                        },
                        "offset": {
                            "type": "integer",
                            "minimum": 0,
                            "description": "Zero-based pagination offset (default: 0)."
                        }
                    },
                    "required": ["query"],
                    "additionalProperties": false
                },
                "annotations": {
                    "readOnlyHint": true,
                    "destructiveHint": false,
                    "idempotentHint": true,
                    "openWorldHint": false
                }
            },
            {
                "name": "engram_read",
                "description": "Read a Live Engram note's Markdown body, metadata, and pending margin proposals by note ID. Rejects private Local or expired notes; supports UTF-8 byte offset pagination within the 8,800-byte inline cap.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "note_id": {
                            "type": "string",
                            "description": "Live note ID returned by engram_list_live or engram_search."
                        },
                        "offset": {
                            "type": "integer",
                            "minimum": 0,
                            "description": "Optional UTF-8 byte offset into the note body for paginated reads (default: 0)."
                        },
                        "max_bytes": {
                            "type": "integer",
                            "minimum": 256,
                            "maximum": 8000,
                            "description": "Optional max body byte budget for this page (capped within the 8,800-byte inline limit)."
                        }
                    },
                    "required": ["note_id"],
                    "additionalProperties": false
                },
                "annotations": {
                    "readOnlyHint": true,
                    "destructiveHint": false,
                    "idempotentHint": true,
                    "openWorldHint": false
                }
            },
            {
                "name": "engram_propose_block",
                "description": "Attach a non-destructive margin suggestion (Whisper) to a Live Engram note. Appears in the Engram window for the user to Accept or Dismiss; never silently overwrites user prose and rejects private Local notes.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "note_id": {
                            "type": "string",
                            "description": "Target Live note ID."
                        },
                        "content": {
                            "type": "string",
                            "description": "Concise Markdown text or checklist item to propose (max 4,096 UTF-8 bytes)."
                        },
                        "source": {
                            "type": "string",
                            "description": "Short attribution label shown on the margin card (e.g. 'Antigravity · auth-refactor')."
                        },
                        "kind": {
                            "type": "string",
                            "enum": ["insight", "task", "link", "cleanup", "title"],
                            "description": "Proposal type: insight (default), task (appends checkbox on accept), link, cleanup, or title (replaces/prepends H1 on accept)."
                        }
                    },
                    "required": ["note_id", "content"],
                    "additionalProperties": false
                },
                "annotations": {
                    "readOnlyHint": false,
                    "destructiveHint": false,
                    "idempotentHint": false,
                    "openWorldHint": false
                }
            },
            {
                "name": "engram_list_proposals",
                "description": "List margin proposals attached to a Live Engram note (pending, accepted, or dismissed). Rejects private Local or expired notes; capped at 8,800 UTF-8 bytes with offset pagination.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "note_id": {
                            "type": "string",
                            "description": "Target Live note ID."
                        },
                        "status": {
                            "type": "string",
                            "enum": ["pending", "accepted", "dismissed"],
                            "description": "Optional status filter."
                        },
                        "offset": {
                            "type": "integer",
                            "minimum": 0,
                            "description": "Zero-based pagination offset (default: 0)."
                        },
                        "limit": {
                            "type": "integer",
                            "minimum": 1,
                            "maximum": 50,
                            "description": "Maximum proposals to return per page (default: 50)."
                        }
                    },
                    "required": ["note_id"],
                    "additionalProperties": false
                },
                "annotations": {
                    "readOnlyHint": true,
                    "destructiveHint": false,
                    "idempotentHint": true,
                    "openWorldHint": false
                }
            },
            {
                "name": "engram_open_pane",
                "title": "Engram Live",
                "description": "Open the read-only Engram Live side-pane MCP App to inspect currently Live notes and pending margin whispers (Absolute Wall 5: zero note-body mutations; private Local notes excluded). All arguments are optional.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "note_id": {
                            "type": "string",
                            "description": "Optional Live note ID to focus when opening the pane."
                        },
                        "workspace": {
                            "type": "string",
                            "description": "Optional workspace filter."
                        },
                        "query": {
                            "type": "string",
                            "description": "Optional FTS5 search query filter."
                        }
                    },
                    "additionalProperties": false
                },
                "annotations": {
                    "readOnlyHint": true,
                    "destructiveHint": false,
                    "idempotentHint": true,
                    "openWorldHint": false
                },
                "_meta": {
                    "ui": {
                        "resourceUri": MCP_APP_RESOURCE_URI
                    },
                    "com.google.antigravity/ui": {
                        "entrypoints": [
                            {
                                "type": "aux_pane",
                                "title": "Engram Live",
                                "hideFloatingComposer": true
                            },
                            {
                                "type": "global",
                                "title": "Engram Live"
                            }
                        ]
                    }
                }
            },
            {
                "name": "engram_app_snapshot",
                "title": "Engram Live Snapshot",
                "description": "App-only read-only hydration snapshot of currently Live Engram notes, selected Live note Markdown body, and margin proposals. Strictly enforces Wall 5 (Live-only, zero note-body mutations).",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "note_id": {
                            "type": "string",
                            "description": "Optional Live note ID to inspect in full."
                        },
                        "workspace": {
                            "type": "string",
                            "description": "Optional workspace filter."
                        },
                        "query": {
                            "type": "string",
                            "description": "Optional FTS5 search query across Live notes."
                        },
                        "proposal_status": {
                            "type": "string",
                            "enum": ["pending", "accepted", "dismissed", "all"],
                            "description": "Proposal status filter for selected note (default: pending)."
                        }
                    },
                    "additionalProperties": false
                },
                "annotations": {
                    "readOnlyHint": true,
                    "destructiveHint": false,
                    "idempotentHint": true,
                    "openWorldHint": false
                },
                "_meta": {
                    "ui": {
                        "visibility": ["app"]
                    }
                }
            }
        ]
    })
}

fn handle_tools_call(store: &VaultStore, params: &Value) -> Result<Value, (i64, String)> {
    let name = params
        .get("name")
        .and_then(Value::as_str)
        .ok_or((-32602, "Missing tool name".to_string()))?;
    let args = params
        .get("arguments")
        .cloned()
        .unwrap_or_else(|| json!({}));

    if name == "engram_open_pane" {
        return handle_open_pane(store, &args);
    }
    if name == "engram_app_snapshot" {
        return handle_app_snapshot(store, &args);
    }

    let text = match name {
        "engram_list_live" => {
            let workspace = args.get("workspace").and_then(Value::as_str);
            let include_body = args
                .get("include_body")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
            let limit = (args
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(MAX_LIST_LIMIT as u64) as usize)
                .clamp(1, MAX_LIST_LIMIT);

            if include_body {
                let notes = store
                    .list_live_full_notes(workspace)
                    .map_err(|e| (-32000, e.to_string()))?;
                pack_list_live_full(notes, offset, limit)
            } else {
                let summaries = store
                    .list_notes(workspace, true)
                    .map_err(|e| (-32000, e.to_string()))?;
                pack_summary_list_page(summaries, offset, limit)
            }
        }
        "engram_search" => {
            let query = args
                .get("query")
                .and_then(Value::as_str)
                .ok_or((-32602, "Missing required argument: query".to_string()))?;
            let workspace = args.get("workspace").and_then(Value::as_str);
            let limit = (args.get("limit").and_then(Value::as_u64).unwrap_or(10) as usize)
                .clamp(1, MAX_SEARCH_LIMIT);
            let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;

            // Strictly enforce Live-only (live_only = true); ignore any caller-injected bypass flag.
            let mut results = store
                .search_notes_with_offset(query, workspace, true, limit + 1, offset)
                .map_err(|e| (-32000, e.to_string()))?;
            let has_more_in_db = results.len() > limit;
            results.truncate(limit);

            pack_search_results(query, results, offset, has_more_in_db)
        }
        "engram_read" => {
            let note_id = args
                .get("note_id")
                .and_then(Value::as_str)
                .ok_or((-32602, "Missing required argument: note_id".to_string()))?;
            let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
            let max_bytes = args
                .get("max_bytes")
                .and_then(Value::as_u64)
                .map(|v| (v as usize).clamp(256, 8_000));

            // Wall 5 hard privacy: single-connection, single-transaction snapshot closes Live->Local TOCTOU.
            let (note, proposals) =
                match store.get_live_note_with_proposals(note_id, Some(ProposalStatus::Pending)) {
                    Ok((n, p)) if n.is_live_now() => (n, p),
                    Ok(_) | Err(VaultError::NoteNotFound(_)) | Err(VaultError::NoteNotLive(_)) => {
                        return Ok(tool_error(WALL5_NOT_LIVE_ERR));
                    }
                    Err(VaultError::InvalidId(_)) if store.note_path(note_id).is_ok() => {
                        return Ok(tool_error(WALL5_NOT_LIVE_ERR));
                    }
                    Err(e) => return Err((-32000, e.to_string())),
                };
            pack_read_response(note, proposals, offset, max_bytes)
        }
        "engram_propose_block" => {
            let note_id = args
                .get("note_id")
                .and_then(Value::as_str)
                .ok_or((-32602, "Missing required argument: note_id".to_string()))?;
            let content = args
                .get("content")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or((-32602, "Missing non-empty argument: content".to_string()))?;
            let source = args
                .get("source")
                .and_then(Value::as_str)
                .unwrap_or("Antigravity");
            let kind = match args.get("kind") {
                None | Some(Value::Null) => ProposalKind::Insight,
                Some(Value::String(raw)) => ProposalKind::parse_strict(raw).ok_or_else(|| {
                    (
                        -32602,
                        format!(
                            "Invalid argument 'kind': '{raw}'. Expected one of: insight, task, link, cleanup, title."
                        ),
                    )
                })?,
                Some(_) => {
                    return Err((
                        -32602,
                        "Invalid argument 'kind': expected string (insight, task, link, cleanup, title)."
                            .to_string(),
                    ));
                }
            };

            let proposal = match store.add_proposal(note_id, source, kind, content) {
                Ok(p) => p,
                Err(VaultError::NoteNotLive(_)) | Err(VaultError::NoteNotFound(_)) => {
                    return Ok(tool_error(WALL5_NOT_LIVE_ERR));
                }
                Err(VaultError::InvalidId(_)) if store.note_path(note_id).is_ok() => {
                    return Ok(tool_error(WALL5_NOT_LIVE_ERR));
                }
                Err(VaultError::InvalidProposal(msg)) => return Ok(tool_error(&msg)),
                Err(err) => return Err((-32000, err.to_string())),
            };
            pack_propose_response(proposal)
        }
        "engram_list_proposals" => {
            let note_id = args
                .get("note_id")
                .and_then(Value::as_str)
                .ok_or((-32602, "Missing required argument: note_id".to_string()))?;
            let status = match args.get("status") {
                None | Some(Value::Null) => None,
                Some(Value::String(raw)) => Some(ProposalStatus::parse_strict(raw).ok_or_else(
                    || {
                        (
                            -32602,
                            format!(
                                "Invalid argument 'status': '{raw}'. Expected one of: pending, accepted, dismissed."
                            ),
                        )
                    },
                )?),
                Some(_) => {
                    return Err((
                        -32602,
                        "Invalid argument 'status': expected string (pending, accepted, dismissed)."
                            .to_string(),
                    ));
                }
            };
            let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
            let limit = (args
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(MAX_LIST_LIMIT as u64) as usize)
                .clamp(1, MAX_LIST_LIMIT);

            // Wall 5 hard privacy: single-connection, single-transaction snapshot closes Live->Local TOCTOU.
            let (_note, proposals) = match store.get_live_note_with_proposals(note_id, status) {
                Ok((n, p)) if n.is_live_now() => (n, p),
                Ok(_) | Err(VaultError::NoteNotFound(_)) | Err(VaultError::NoteNotLive(_)) => {
                    return Ok(tool_error(WALL5_NOT_LIVE_ERR));
                }
                Err(VaultError::InvalidId(_)) if store.note_path(note_id).is_ok() => {
                    return Ok(tool_error(WALL5_NOT_LIVE_ERR));
                }
                Err(e) => return Err((-32000, e.to_string())),
            };
            pack_proposals_page(note_id, proposals, offset, limit)
        }
        other => return Err((-32602, format!("Unknown tool: {other}"))),
    };

    debug_assert!(
        text.len() <= MAX_INLINE_BYTES,
        "MCP tool response exceeded {MAX_INLINE_BYTES} bytes: {}",
        text.len()
    );

    Ok(json!({
        "content": [
            {
                "type": "text",
                "text": text
            }
        ],
        "isError": false
    }))
}

fn tool_error(msg: &str) -> Value {
    let safe_msg = &msg[..snap_utf8_floor(msg, MAX_INLINE_BYTES)];
    json!({
        "content": [
            {
                "type": "text",
                "text": safe_msg
            }
        ],
        "isError": true
    })
}

fn opt_trimmed_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn unix_now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn handle_open_pane(store: &VaultStore, args: &Value) -> Result<Value, (i64, String)> {
    let req_note_id = opt_trimmed_str(args, "note_id");
    let workspace = opt_trimmed_str(args, "workspace");
    let query = opt_trimmed_str(args, "query");

    let resolved_note_id = if let Some(nid) = req_note_id {
        match store.get_note(nid) {
            Ok(note) if note.is_live_now() => Some(note.id),
            Ok(_) | Err(VaultError::NoteNotFound(_)) | Err(VaultError::NoteNotLive(_)) => {
                return Ok(tool_error(WALL5_NOT_LIVE_ERR));
            }
            Err(VaultError::InvalidId(_)) if store.note_path(nid).is_ok() => {
                return Ok(tool_error(WALL5_NOT_LIVE_ERR));
            }
            Err(e) => return Err((-32000, e.to_string())),
        }
    } else {
        None
    };

    let live_notes = store
        .list_live_full_notes(workspace)
        .map_err(|e| (-32000, e.to_string()))?;
    let live_count = live_notes.len();
    let pending_count: usize = live_notes.iter().map(|n| n.pending_proposals).sum();
    let open_task_count: usize = live_notes
        .iter()
        .map(|n| count_open_markdown_tasks(&n.body))
        .sum();

    let safe_ws = workspace.map(|w| cap_string_to_json_budget(w, 256).0);
    let safe_query = query.map(|q| cap_string_to_json_budget(q, 256).0);

    let structured = json!({
        "selectedNoteId": resolved_note_id,
        "workspace": safe_ws,
        "query": safe_query,
        "liveCount": live_count,
        "pendingProposalCount": pending_count,
        "openTaskCount": open_task_count
    });
    let summary = format!(
        "Opened Engram Live pane (live_notes={live_count}, pending_whispers={pending_count}, open_tasks={open_task_count}, read_only_wall5=true)."
    );
    let summary_capped = &summary[..snap_utf8_floor(&summary, MAX_OPEN_PANE_BYTES)];

    debug_assert!(summary_capped.len() <= MAX_OPEN_PANE_BYTES);
    debug_assert!(serialize_compact(&structured).len() <= MAX_OPEN_PANE_BYTES);

    Ok(json!({
        "content": [
            {
                "type": "text",
                "text": summary_capped
            }
        ],
        "structuredContent": structured,
        "isError": false
    }))
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct SnapshotNoteSummary {
    id: String,
    title: String,
    workspace: Option<String>,
    pinned: bool,
    live: bool,
    live_until: Option<String>,
    updated: String,
    preview: String,
    pending_proposals: usize,
    tags: Vec<String>,
    open_tasks: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct SnapshotSelectedNote<'a> {
    id: &'a str,
    title: &'a str,
    workspace: Option<&'a str>,
    pinned: bool,
    live: bool,
    live_until: Option<&'a str>,
    updated: &'a str,
    file_path: &'a str,
    pending_proposals: usize,
    body: &'a str,
    body_truncated: bool,
    total_body_bytes: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct SnapshotProposal {
    id: String,
    note_id: String,
    source: String,
    kind: ProposalKind,
    content: String,
    status: ProposalStatus,
    created: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    note_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    workspace: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct SnapshotTask {
    hash: String,
    note_id: String,
    note_title: String,
    workspace: Option<String>,
    note_pinned: bool,
    line_number: usize,
    text: String,
    stage: &'static str,
    priority: Option<u8>,
    needle_status: Option<&'static str>,
    needle_proposal_id: Option<String>,
    run_status: Option<&'static str>,
    run_proposal_id: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct EngramAppSnapshot<'a> {
    generated_at: &'a str,
    live_count: usize,
    total_pending_proposals: usize,
    total_open_tasks: usize,
    workspaces: &'a [String],
    notes: &'a [SnapshotNoteSummary],
    notes_truncated: bool,
    selected_note: Option<SnapshotSelectedNote<'a>>,
    selected_note_tasks: &'a [SnapshotTask],
    proposals: &'a [SnapshotProposal],
    proposals_truncated: bool,
    all_pending_proposals: &'a [SnapshotProposal],
    all_pending_truncated: bool,
    all_open_tasks: &'a [SnapshotTask],
    all_open_tasks_truncated: bool,
    wall5_read_only: bool,
}

fn proposal_to_snapshot_struct(
    p: &Proposal,
    note_title: Option<&str>,
    workspace: Option<&str>,
) -> SnapshotProposal {
    SnapshotProposal {
        id: p.id.clone(),
        note_id: p.note_id.clone(),
        source: p.source.clone(),
        kind: p.kind,
        content: p.content.clone(),
        status: p.status,
        created: p.created.clone(),
        note_title: note_title.map(str::to_string),
        workspace: workspace.map(str::to_string),
    }
}

#[allow(clippy::too_many_arguments)]
fn build_app_snapshot<'a>(
    generated_at: &'a str,
    live_count: usize,
    total_pending_proposals: usize,
    total_open_tasks: usize,
    workspaces: &'a [String],
    selected_note_ref: Option<&'a Note>,
    body_cap: usize,
    notes_slice: &'a [SnapshotNoteSummary],
    notes_trunc: bool,
    sel_props: &'a [SnapshotProposal],
    sel_trunc: bool,
    sel_tasks: &'a [SnapshotTask],
    all_props: &'a [SnapshotProposal],
    all_trunc: bool,
    all_tasks: &'a [SnapshotTask],
    tasks_trunc: bool,
) -> EngramAppSnapshot<'a> {
    let selected_val = selected_note_ref.map(|sel| {
        let cut = snap_utf8_floor(&sel.body, body_cap);
        let truncated = cut < sel.body.len();
        SnapshotSelectedNote {
            id: &sel.id,
            title: &sel.title,
            workspace: sel.workspace.as_deref(),
            pinned: sel.pinned,
            live: sel.live,
            live_until: sel.live_until.as_deref(),
            updated: &sel.updated,
            file_path: &sel.file_path,
            pending_proposals: sel.pending_proposals,
            body: &sel.body[..cut],
            body_truncated: truncated,
            total_body_bytes: sel.body.len(),
        }
    });
    EngramAppSnapshot {
        generated_at,
        live_count,
        total_pending_proposals,
        total_open_tasks,
        workspaces,
        notes: notes_slice,
        notes_truncated: notes_trunc,
        selected_note: selected_val,
        selected_note_tasks: sel_tasks,
        proposals: sel_props,
        proposals_truncated: sel_trunc,
        all_pending_proposals: all_props,
        all_pending_truncated: all_trunc,
        all_open_tasks: all_tasks,
        all_open_tasks_truncated: tasks_trunc,
        wall5_read_only: true,
    }
}

fn handle_app_snapshot(store: &VaultStore, args: &Value) -> Result<Value, (i64, String)> {
    let req_note_id = opt_trimmed_str(args, "note_id");
    let workspace = opt_trimmed_str(args, "workspace");
    let query = opt_trimmed_str(args, "query");

    let proposal_status_filter: Option<ProposalStatus> = match args.get("proposal_status") {
        None | Some(Value::Null) => Some(ProposalStatus::Pending),
        Some(Value::String(raw)) => {
            if raw.trim().eq_ignore_ascii_case("all") {
                None
            } else {
                Some(ProposalStatus::parse_strict(raw).ok_or_else(|| {
                    (
                        -32602,
                        format!(
                            "Invalid argument 'proposal_status': '{raw}'. Expected one of: pending, accepted, dismissed, all."
                        ),
                    )
                })?)
            }
        }
        Some(_) => {
            return Err((
                -32602,
                "Invalid argument 'proposal_status': expected string (pending, accepted, dismissed, all)."
                    .to_string(),
            ));
        }
    };

    // Single SQLite connection + single disk stat-sync + single joined proposal query.
    let snap = match store.load_live_snapshot(req_note_id, workspace, query, MAX_LIST_LIMIT) {
        Ok(s) => s,
        Err(VaultError::NoteNotLive(_)) | Err(VaultError::NoteNotFound(_)) => {
            return Ok(tool_error(WALL5_NOT_LIVE_ERR));
        }
        Err(e) => return Err((-32000, e.to_string())),
    };

    let live_full_by_id: HashMap<&str, (&Note, &str)> = snap
        .live_notes
        .iter()
        .map(|(n, prev)| (n.id.as_str(), (n, prev.as_str())))
        .collect();

    let mut workspace_set: BTreeSet<String> = BTreeSet::new();
    let mut all_pending_raw: Vec<(Proposal, String, Option<String>)> = Vec::new();
    let mut all_tasks_raw: Vec<(u8, bool, u8, String, String, usize, SnapshotTask)> = Vec::new();

    for (note, _) in &snap.live_notes {
        if let Some(ws) = note.workspace.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            workspace_set.insert(ws.to_string());
        }
        let all_note_props = snap
            .proposals_by_note
            .get(&note.id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        for prop in all_note_props
            .iter()
            .filter(|p| p.status == ProposalStatus::Pending)
        {
            all_pending_raw.push((prop.clone(), note.title.clone(), note.workspace.clone()));
        }
        let parsed_tasks = extract_open_markdown_tasks(&note.body);
        for task in parsed_tasks {
            let (needle_match, run_match) = match_task_proposals(&task.hash, all_note_props);
            let task_struct = SnapshotTask {
                hash: task.hash,
                note_id: note.id.clone(),
                note_title: note.title.clone(),
                workspace: note.workspace.clone(),
                note_pinned: note.pinned,
                line_number: task.line_number,
                text: task.text,
                stage: task.stage,
                priority: task.priority,
                needle_status: needle_match.as_ref().map(|(st, _)| *st),
                needle_proposal_id: needle_match.as_ref().map(|(_, id)| id.clone()),
                run_status: run_match.as_ref().map(|(st, _)| *st),
                run_proposal_id: run_match.as_ref().map(|(_, id)| id.clone()),
            };
            let prio_rank = task.priority.unwrap_or(3);
            let st_rank = stage_sort_rank(task.stage);
            all_tasks_raw.push((
                prio_rank,
                note.pinned,
                st_rank,
                note.updated.clone(),
                note.id.clone(),
                task.line_number,
                task_struct,
            ));
        }
    }

    let live_count = snap.live_notes.len();
    let total_pending_proposals = all_pending_raw.len();
    let total_open_tasks = all_tasks_raw.len();

    all_pending_raw.sort_by(|a, b| b.0.created.cmp(&a.0.created).then_with(|| b.0.id.cmp(&a.0.id)));
    let mut all_pending_truncated = all_pending_raw.len() > MAX_APP_PROPOSALS_PER_LIST;
    all_pending_raw.truncate(MAX_APP_PROPOSALS_PER_LIST);
    let mut all_pending_vals: Vec<SnapshotProposal> = all_pending_raw
        .iter()
        .map(|(p, title, ws)| proposal_to_snapshot_struct(p, Some(title.as_str()), ws.as_deref()))
        .collect();

    all_tasks_raw.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| a.2.cmp(&b.2))
            .then_with(|| b.3.cmp(&a.3))
            .then_with(|| a.4.cmp(&b.4))
            .then_with(|| a.5.cmp(&b.5))
    });
    let mut all_tasks_truncated = all_tasks_raw.len() > MAX_APP_TASKS_PER_LIST;
    all_tasks_raw.truncate(MAX_APP_TASKS_PER_LIST);
    let mut all_tasks_vals: Vec<SnapshotTask> = all_tasks_raw.into_iter().map(|t| t.6).collect();

    let mut filtered_notes: Vec<SnapshotNoteSummary> = Vec::new();
    let mut first_filtered_id: Option<String> = None;
    let mut notes_truncated = false;

    if let Some(hits) = snap.search_hits {
        for hit in hits {
            if let Some((full, _)) = live_full_by_id.get(hit.id.as_str()) {
                if first_filtered_id.is_none() {
                    first_filtered_id = Some(hit.id.clone());
                }
                filtered_notes.push(SnapshotNoteSummary {
                    id: hit.id,
                    title: hit.title,
                    workspace: hit.workspace,
                    pinned: hit.pinned,
                    live: hit.live,
                    live_until: hit.live_until,
                    updated: hit.updated,
                    preview: hit.preview,
                    pending_proposals: hit.pending_proposals,
                    tags: extract_note_tags(&full.body, 6),
                    open_tasks: count_open_markdown_tasks(&full.body),
                });
            }
        }
    } else {
        let mut matched_count = 0usize;
        for (note, preview) in snap.live_notes.iter().filter(|(n, _)| match workspace {
            Some(ws) => n
                .workspace
                .as_deref()
                .is_some_and(|w| w.eq_ignore_ascii_case(ws)),
            None => true,
        }) {
            matched_count += 1;
            if filtered_notes.len() >= MAX_LIST_LIMIT {
                notes_truncated = true;
                continue;
            }
            if first_filtered_id.is_none() {
                first_filtered_id = Some(note.id.clone());
            }
            filtered_notes.push(SnapshotNoteSummary {
                id: note.id.clone(),
                title: note.title.clone(),
                workspace: note.workspace.clone(),
                pinned: note.pinned,
                live: note.live,
                live_until: note.live_until.clone(),
                updated: note.updated.clone(),
                preview: preview.clone(),
                pending_proposals: note.pending_proposals,
                tags: extract_note_tags(&note.body, 6),
                open_tasks: count_open_markdown_tasks(&note.body),
            });
        }
        let _ = matched_count;
    }

    let selected_note_ref: Option<Note> = if let Some(n) = snap.explicit_note {
        Some(n)
    } else if let Some(fid) = first_filtered_id.as_deref() {
        live_full_by_id.get(fid).map(|(n, _)| (*n).clone())
    } else {
        None
    };

    let mut selected_proposals_vals: Vec<SnapshotProposal> = Vec::new();
    let mut selected_tasks_vals: Vec<SnapshotTask> = Vec::new();
    let mut proposals_truncated = false;
    let mut selected_body_limit = MAX_APP_NOTE_BODY_BYTES;

    if let Some(sel) = selected_note_ref.as_ref() {
        let cached_props = snap
            .proposals_by_note
            .get(&sel.id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let mut props: Vec<Proposal> = match proposal_status_filter {
            Some(st) => cached_props
                .iter()
                .filter(|p| p.status == st)
                .cloned()
                .collect(),
            None => cached_props.to_vec(),
        };
        props.sort_by(|a, b| b.created.cmp(&a.created).then_with(|| b.id.cmp(&a.id)));
        if props.len() > MAX_APP_PROPOSALS_PER_LIST {
            proposals_truncated = true;
            props.truncate(MAX_APP_PROPOSALS_PER_LIST);
        }
        selected_proposals_vals = props
            .iter()
            .map(|p| proposal_to_snapshot_struct(p, Some(&sel.title), sel.workspace.as_deref()))
            .collect();

        for task in extract_open_markdown_tasks(&sel.body)
            .into_iter()
            .take(MAX_APP_TASKS_PER_LIST)
        {
            let (needle_match, run_match) = match_task_proposals(&task.hash, cached_props);
            selected_tasks_vals.push(SnapshotTask {
                hash: task.hash,
                note_id: sel.id.clone(),
                note_title: sel.title.clone(),
                workspace: sel.workspace.clone(),
                note_pinned: sel.pinned,
                line_number: task.line_number,
                text: task.text,
                stage: task.stage,
                priority: task.priority,
                needle_status: needle_match.as_ref().map(|(st, _)| *st),
                needle_proposal_id: needle_match.as_ref().map(|(_, id)| id.clone()),
                run_status: run_match.as_ref().map(|(st, _)| *st),
                run_proposal_id: run_match.as_ref().map(|(_, id)| id.clone()),
            });
        }
    }

    let workspaces_vec: Vec<String> = workspace_set.into_iter().collect();
    let generated_at = unix_now_ms().to_string();

    let measure_snapshot = |body_cap: usize,
                            notes_slice: &[SnapshotNoteSummary],
                            notes_trunc: bool,
                            sel_props: &[SnapshotProposal],
                            sel_trunc: bool,
                            sel_tasks: &[SnapshotTask],
                            all_props: &[SnapshotProposal],
                            all_trunc: bool,
                            all_tasks: &[SnapshotTask],
                            tasks_trunc: bool|
     -> usize {
        let s = build_app_snapshot(
            &generated_at,
            live_count,
            total_pending_proposals,
            total_open_tasks,
            &workspaces_vec,
            selected_note_ref.as_ref(),
            body_cap,
            notes_slice,
            notes_trunc,
            sel_props,
            sel_trunc,
            sel_tasks,
            all_props,
            all_trunc,
            all_tasks,
            tasks_trunc,
        );
        serde_json::to_string(&s).map(|j| j.len()).unwrap_or(usize::MAX)
    };

    // Deterministically enforce <= 256 KiB structuredContent ceiling across ALL lists including `notes`.
    while measure_snapshot(
        selected_body_limit,
        &filtered_notes,
        notes_truncated,
        &selected_proposals_vals,
        proposals_truncated,
        &selected_tasks_vals,
        &all_pending_vals,
        all_pending_truncated,
        &all_tasks_vals,
        all_tasks_truncated,
    ) > MAX_APP_SNAPSHOT_BYTES
        && selected_body_limit > 0
    {
        selected_body_limit /= 2;
    }
    while measure_snapshot(
        selected_body_limit,
        &filtered_notes,
        notes_truncated,
        &selected_proposals_vals,
        proposals_truncated,
        &selected_tasks_vals,
        &all_pending_vals,
        all_pending_truncated,
        &all_tasks_vals,
        all_tasks_truncated,
    ) > MAX_APP_SNAPSHOT_BYTES
        && !all_pending_vals.is_empty()
    {
        all_pending_vals.pop();
        all_pending_truncated = true;
    }
    while measure_snapshot(
        selected_body_limit,
        &filtered_notes,
        notes_truncated,
        &selected_proposals_vals,
        proposals_truncated,
        &selected_tasks_vals,
        &all_pending_vals,
        all_pending_truncated,
        &all_tasks_vals,
        all_tasks_truncated,
    ) > MAX_APP_SNAPSHOT_BYTES
        && !all_tasks_vals.is_empty()
    {
        all_tasks_vals.pop();
        all_tasks_truncated = true;
    }
    while measure_snapshot(
        selected_body_limit,
        &filtered_notes,
        notes_truncated,
        &selected_proposals_vals,
        proposals_truncated,
        &selected_tasks_vals,
        &all_pending_vals,
        all_pending_truncated,
        &all_tasks_vals,
        all_tasks_truncated,
    ) > MAX_APP_SNAPSHOT_BYTES
        && !selected_tasks_vals.is_empty()
    {
        selected_tasks_vals.pop();
    }
    while measure_snapshot(
        selected_body_limit,
        &filtered_notes,
        notes_truncated,
        &selected_proposals_vals,
        proposals_truncated,
        &selected_tasks_vals,
        &all_pending_vals,
        all_pending_truncated,
        &all_tasks_vals,
        all_tasks_truncated,
    ) > MAX_APP_SNAPSHOT_BYTES
        && !selected_proposals_vals.is_empty()
    {
        selected_proposals_vals.pop();
        proposals_truncated = true;
    }
    while measure_snapshot(
        selected_body_limit,
        &filtered_notes,
        notes_truncated,
        &selected_proposals_vals,
        proposals_truncated,
        &selected_tasks_vals,
        &all_pending_vals,
        all_pending_truncated,
        &all_tasks_vals,
        all_tasks_truncated,
    ) > MAX_APP_SNAPSHOT_BYTES
        && !filtered_notes.is_empty()
    {
        filtered_notes.pop();
        notes_truncated = true;
    }

    let final_snapshot = build_app_snapshot(
        &generated_at,
        live_count,
        total_pending_proposals,
        total_open_tasks,
        &workspaces_vec,
        selected_note_ref.as_ref(),
        selected_body_limit,
        &filtered_notes,
        notes_truncated,
        &selected_proposals_vals,
        proposals_truncated,
        &selected_tasks_vals,
        &all_pending_vals,
        all_pending_truncated,
        &all_tasks_vals,
        all_tasks_truncated,
    );
    let structured =
        serde_json::to_value(&final_snapshot).map_err(|e| (-32000, e.to_string()))?;

    let summary = format!(
        "Engram Live snapshot: {} live notes, {} pending whispers, {} open tasks.",
        live_count, total_pending_proposals, total_open_tasks
    );

    Ok(json!({
        "content": [
            {
                "type": "text",
                "text": summary
            }
        ],
        "structuredContent": structured,
        "isError": false
    }))
}

fn handle_resources_list(store: &VaultStore, params: &Value) -> Result<Value, (i64, String)> {
    let live_notes = store
        .list_notes(None, true)
        .map_err(|e| (-32000, e.to_string()))?;

    let offset = params
        .get("cursor")
        .and_then(Value::as_str)
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(0);

    let mut all_resources = Vec::with_capacity(live_notes.len() + 3);
    all_resources.push(json!({
        "uri": "engram://active",
        "name": "Active Live Notes",
        "description": "Combined Markdown view of all notes currently active Live in Engram (supports ?offset=<byte> pagination).",
        "mimeType": "text/markdown"
    }));
    all_resources.push(json!({
        "uri": "engram://ribbon",
        "name": "Active Live Notes Ribbon (L0)",
        "description": "Compact L0 header ribbon (~110 B/note: id | title | workspace | tags | open_tasks | pending_whispers) across Live Engram notes.",
        "mimeType": "text/markdown"
    }));
    all_resources.push(json!({
        "uri": MCP_APP_RESOURCE_URI,
        "name": "Engram Live App",
        "description": "Read-only interactive MCP App view for Live Engram notes and pending margin whispers (Absolute Wall 5).",
        "mimeType": MCP_APP_MIME_TYPE,
        "_meta": mcp_app_ui_meta()
    }));

    for note in live_notes {
        let ws = note
            .workspace
            .as_deref()
            .map(|w| format!(" [{w}]"))
            .unwrap_or_default();
        all_resources.push(json!({
            "uri": format!("engram://note/{}", note.id),
            "name": format!("{}{}", note.title, ws),
            "description": note.preview,
            "mimeType": "text/markdown"
        }));
    }

    let total = all_resources.len();
    let build = |packed: &[Value], next_cursor: Option<String>| -> Value {
        if let Some(cursor) = next_cursor {
            json!({
                "resources": packed,
                "nextCursor": cursor
            })
        } else {
            json!({ "resources": packed })
        }
    };

    let mut packed: Vec<Value> = Vec::new();
    for item in all_resources.into_iter().skip(offset) {
        packed.push(item);
        let more_after = offset + packed.len() < total;
        let next_cursor = if more_after {
            Some((offset + packed.len()).to_string())
        } else {
            None
        };
        let encoded = serialize_compact(&build(&packed, next_cursor));
        if encoded.len() > MAX_INLINE_BYTES {
            let overflow = packed.pop().unwrap();
            if packed.is_empty() {
                let more_after_one = offset + 1 < total;
                let single_next = if more_after_one {
                    Some((offset + 1).to_string())
                } else {
                    None
                };
                let fitted = fit_single_resource_entry(overflow, &|entry| {
                    serialize_compact(&build(&[entry], single_next.clone()))
                });
                packed.push(fitted);
            }
            break;
        }
    }

    let more_after = offset + packed.len() < total;
    let next_cursor = if more_after {
        Some((offset + packed.len()).to_string())
    } else {
        None
    };
    let result = build(&packed, next_cursor);
    debug_assert!(
        serialize_compact(&result).len() <= MAX_INLINE_BYTES,
        "resources/list response exceeded {MAX_INLINE_BYTES} B"
    );
    Ok(result)
}

fn fit_single_resource_entry(
    mut entry: Value,
    make_envelope: &dyn Fn(Value) -> String,
) -> Value {
    if let Some(obj) = entry.as_object_mut() {
        let orig_desc = obj
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let (capped_desc, _) = cap_string_to_json_budget(&orig_desc, 1024);
        obj.insert("description".into(), json!(capped_desc));
        if make_envelope(Value::Object(obj.clone())).len() <= MAX_INLINE_BYTES {
            return Value::Object(obj.clone());
        }
        obj.insert("description".into(), json!(""));
        let orig_name = obj
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let (capped_name, _) = cap_string_to_json_budget(&orig_name, 512);
        obj.insert("name".into(), json!(capped_name));
    }
    entry
}

fn handle_resources_read(store: &VaultStore, params: &Value) -> Result<Value, (i64, String)> {
    let uri = params
        .get("uri")
        .and_then(Value::as_str)
        .ok_or((-32602, "Missing resource uri".to_string()))?;

    let (base_uri, offset) = parse_uri_with_offset(uri);

    if base_uri == MCP_APP_RESOURCE_URI {
        return Ok(json!({
            "contents": [{
                "uri": MCP_APP_RESOURCE_URI,
                "mimeType": MCP_APP_MIME_TYPE,
                "text": MCP_APP_HTML,
                "_meta": mcp_app_ui_meta()
            }]
        }));
    }

    if base_uri == "engram://ribbon" {
        let notes = store
            .list_live_full_notes(None)
            .map_err(|e| (-32000, e.to_string()))?;
        let md = render_engram_ribbon(&notes);
        let capped = cap_markdown_resource("engram://ribbon", &md, offset);
        return Ok(json!({
            "contents": [{
                "uri": uri,
                "mimeType": "text/markdown",
                "text": capped
            }]
        }));
    }

    if base_uri == "engram://active" {
        let notes = store
            .list_live_full_notes(None)
            .map_err(|e| (-32000, e.to_string()))?;
        let mut md = String::new();
        if notes.is_empty() {
            md.push_str("_No notes are currently toggled Live in Engram._\n");
        } else {
            for (idx, note) in notes.iter().enumerate() {
                if idx > 0 {
                    md.push_str("\n---\n\n");
                }
                let ws = note.workspace.as_deref().unwrap_or("global");
                md.push_str(&format!(
                    "<!-- note_id: {} | workspace: {} | updated: {} -->\n{}\n",
                    note.id,
                    ws,
                    note.updated,
                    note.body.trim()
                ));
            }
        }
        let capped = cap_markdown_resource("engram://active", &md, offset);
        return Ok(json!({
            "contents": [{
                "uri": uri,
                "mimeType": "text/markdown",
                "text": capped
            }]
        }));
    }

    if let Some(note_id) = base_uri.strip_prefix("engram://note/") {
        let note = match store.get_note(note_id) {
            Ok(n) if n.is_live_now() => n,
            Ok(_) | Err(VaultError::NoteNotFound(_)) | Err(VaultError::NoteNotLive(_)) => {
                return Err((-32001, WALL5_NOT_LIVE_ERR.to_string()));
            }
            Err(VaultError::InvalidId(_)) if store.note_path(note_id).is_ok() => {
                return Err((-32001, WALL5_NOT_LIVE_ERR.to_string()));
            }
            Err(e) => return Err((-32000, e.to_string())),
        };
        let capped = cap_markdown_resource(base_uri, &note.body, offset);
        return Ok(json!({
            "contents": [{
                "uri": uri,
                "mimeType": "text/markdown",
                "text": capped
            }]
        }));
    }

    Err((-32602, format!("Unknown resource URI: {uri}")))
}

fn parse_uri_with_offset(uri: &str) -> (&str, usize) {
    let Some((base, query)) = uri.split_once('?') else {
        return (uri, 0);
    };
    let mut offset = 0usize;
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == "offset" {
                if let Ok(parsed) = v.parse::<usize>() {
                    offset = parsed;
                }
            }
        }
    }
    (base, offset)
}

fn snap_utf8_floor(s: &str, max_bytes: usize) -> usize {
    let mut idx = max_bytes.min(s.len());
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn snap_utf8_ceil(s: &str, byte_offset: usize) -> usize {
    let mut idx = byte_offset.min(s.len());
    while idx < s.len() && !s.is_char_boundary(idx) {
        idx += 1;
    }
    idx
}

fn serialize_compact(val: &Value) -> String {
    serde_json::to_string(val).unwrap_or_else(|_| "{}".to_string())
}

/// Truncate `raw` at a valid UTF-8 boundary so `serde_json::to_string(prefix).len() <= max_json_bytes`.
fn cap_string_to_json_budget(raw: &str, max_json_bytes: usize) -> (String, bool) {
    if serialize_compact(&json!(raw)).len() <= max_json_bytes {
        return (raw.to_string(), false);
    }
    let mut lo = 0usize;
    let mut hi = raw.len();
    let mut best_cut = 0usize;
    while lo <= hi {
        let mid = lo + (hi - lo) / 2;
        let cut = snap_utf8_floor(raw, mid);
        let encoded_len = serialize_compact(&json!(&raw[..cut])).len();
        if encoded_len <= max_json_bytes {
            best_cut = cut;
            if mid == hi {
                break;
            }
            lo = mid + 1;
        } else {
            if mid == 0 {
                break;
            }
            hi = mid - 1;
        }
    }
    (raw[..best_cut].to_string(), true)
}

fn cap_note_metadata_fields(note: &mut Note) -> bool {
    let mut truncated = false;
    if let Some(ws) = note.workspace.as_deref() {
        let (capped_ws, t) = cap_string_to_json_budget(ws, MAX_NOTE_WORKSPACE_JSON_BYTES);
        if t {
            note.workspace = Some(capped_ws);
            truncated = true;
        }
    }
    let (capped_title, t_title) = cap_string_to_json_budget(&note.title, MAX_NOTE_TITLE_JSON_BYTES);
    if t_title {
        note.title = capped_title;
        truncated = true;
    }
    let (capped_path, t_path) =
        cap_string_to_json_budget(&note.file_path, MAX_NOTE_FILE_PATH_JSON_BYTES);
    if t_path {
        note.file_path = capped_path;
        truncated = true;
    }
    let (capped_created, t_created) =
        cap_string_to_json_budget(&note.created, MAX_NOTE_TIMESTAMP_JSON_BYTES);
    if t_created {
        note.created = capped_created;
        truncated = true;
    }
    let (capped_updated, t_updated) =
        cap_string_to_json_budget(&note.updated, MAX_NOTE_TIMESTAMP_JSON_BYTES);
    if t_updated {
        note.updated = capped_updated;
        truncated = true;
    }
    truncated
}

fn fit_single_summary_in_list(
    summary: &engram_core::NoteSummary,
    make_envelope: &dyn Fn(Value) -> String,
) -> Value {
    let mut clone = summary.clone();
    let (capped_preview, _) = cap_string_to_json_budget(&clone.preview, 1024);
    clone.preview = capped_preview;
    let (capped_title, _) = cap_string_to_json_budget(&clone.title, MAX_NOTE_TITLE_JSON_BYTES);
    clone.title = capped_title;
    if let Some(ws) = clone.workspace.as_deref() {
        let (capped_ws, _) = cap_string_to_json_budget(ws, MAX_NOTE_WORKSPACE_JSON_BYTES);
        clone.workspace = Some(capped_ws);
    }
    let (capped_created, _) =
        cap_string_to_json_budget(&clone.created, MAX_NOTE_TIMESTAMP_JSON_BYTES);
    clone.created = capped_created;
    let (capped_updated, _) =
        cap_string_to_json_budget(&clone.updated, MAX_NOTE_TIMESTAMP_JSON_BYTES);
    clone.updated = capped_updated;
    let mut val = serde_json::to_value(&clone).unwrap_or(Value::Null);
    if let Some(obj) = val.as_object_mut() {
        obj.insert("summaryTruncated".into(), json!(true));
    }
    if make_envelope(val.clone()).len() <= MAX_INLINE_BYTES {
        return val;
    }
    clone.preview.clear();
    let mut fallback = serde_json::to_value(&clone).unwrap_or(Value::Null);
    if let Some(obj) = fallback.as_object_mut() {
        obj.insert("summaryTruncated".into(), json!(true));
    }
    if make_envelope(fallback.clone()).len() <= MAX_INLINE_BYTES {
        return fallback;
    }
    let (capped_id, _) = cap_string_to_json_budget(&clone.id, 256);
    clone.id = capped_id;
    let mut emergency = serde_json::to_value(&clone).unwrap_or(Value::Null);
    if let Some(obj) = emergency.as_object_mut() {
        obj.insert("summaryTruncated".into(), json!(true));
    }
    emergency
}

fn pack_summary_list_page(
    summaries: Vec<engram_core::NoteSummary>,
    offset: usize,
    limit: usize,
) -> String {
    let total_count = summaries.len();
    let window: Vec<engram_core::NoteSummary> =
        summaries.into_iter().skip(offset).take(limit).collect();

    let build = |packed: &[Value], truncated: bool, next_offset: Option<usize>| -> String {
        serialize_compact(&json!({
            "count": packed.len(),
            "totalCount": total_count,
            "offset": offset,
            "nextOffset": next_offset,
            "truncated": truncated,
            "notes": packed
        }))
    };

    let mut packed: Vec<Value> = Vec::new();
    let mut hit_cap = false;
    let mut item_truncated = false;

    for summary in window {
        let val = serde_json::to_value(&summary).unwrap_or(Value::Null);
        packed.push(val);
        let more_after = offset
            .checked_add(packed.len())
            .is_some_and(|next| next < total_count);
        let candidate = build(
            &packed,
            more_after,
            if more_after {
                offset.checked_add(packed.len())
            } else {
                None
            },
        );
        if candidate.len() > MAX_INLINE_BYTES {
            packed.pop();
            if packed.is_empty() {
                let more_after_one = offset
                    .checked_add(1)
                    .is_some_and(|next| next < total_count);
                let next_off = if more_after_one {
                    offset.checked_add(1)
                } else {
                    None
                };
                let fitted = fit_single_summary_in_list(&summary, &|s_val| {
                    build(&[s_val], true, next_off)
                });
                packed.push(fitted);
                item_truncated = true;
            }
            hit_cap = true;
            break;
        }
    }

    let more_after = offset
        .checked_add(packed.len())
        .is_some_and(|next| next < total_count);
    let truncated = hit_cap || item_truncated || more_after;
    let next_offset = if more_after {
        offset.checked_add(packed.len())
    } else {
        None
    };
    build(&packed, truncated, next_offset)
}

fn fit_single_proposal_in_list(
    proposal: &Proposal,
    make_envelope: &dyn Fn(Value) -> String,
) -> Value {
    let (capped_source, _) = cap_string_to_json_budget(&proposal.source, 256);
    let mut lo = 0usize;
    let mut hi = proposal.content.len();
    let mut best_cut = 0usize;

    while lo <= hi {
        let mid = lo + (hi - lo) / 2;
        let cut = snap_utf8_floor(&proposal.content, mid);
        let mut clone = proposal.clone();
        clone.source = capped_source.clone();
        clone.content = proposal.content[..cut].to_string();
        let mut val = serde_json::to_value(&clone).unwrap_or(Value::Null);
        if let Some(obj) = val.as_object_mut() {
            obj.insert("contentTruncated".into(), json!(true));
            obj.insert("totalContentBytes".into(), json!(proposal.content.len()));
        }
        if make_envelope(val).len() <= MAX_INLINE_BYTES {
            best_cut = cut;
            if mid == hi {
                break;
            }
            lo = mid + 1;
        } else {
            if mid == 0 {
                break;
            }
            hi = mid - 1;
        }
    }

    let mut clone = proposal.clone();
    clone.source = capped_source;
    clone.content = proposal.content[..best_cut].to_string();
    let mut val = serde_json::to_value(&clone).unwrap_or(Value::Null);
    if let Some(obj) = val.as_object_mut() {
        obj.insert("contentTruncated".into(), json!(true));
        obj.insert("totalContentBytes".into(), json!(proposal.content.len()));
    }
    val
}

fn pack_proposals_page(
    note_id: &str,
    proposals: Vec<Proposal>,
    offset: usize,
    limit: usize,
) -> String {
    let total_count = proposals.len();
    let window: Vec<Proposal> = proposals.into_iter().skip(offset).take(limit).collect();

    let build = |packed: &[Value], truncated: bool, next_offset: Option<usize>| -> String {
        serialize_compact(&json!({
            "noteId": note_id,
            "count": packed.len(),
            "totalCount": total_count,
            "offset": offset,
            "nextOffset": next_offset,
            "truncated": truncated,
            "proposals": packed
        }))
    };

    let mut packed: Vec<Value> = Vec::new();
    let mut hit_cap = false;
    let mut first_content_truncated = false;

    for prop in window {
        let val = serde_json::to_value(&prop).unwrap_or(Value::Null);
        packed.push(val);
        let more_after = offset + packed.len() < total_count;
        let candidate = build(
            &packed,
            more_after,
            if more_after {
                Some(offset + packed.len())
            } else {
                None
            },
        );
        if candidate.len() > MAX_INLINE_BYTES {
            packed.pop();
            if packed.is_empty() {
                // Single proposal expanded > 8,800 B under JSON escaping (e.g. control chars).
                // Truncate its echoed content so this page makes strict forward progress without stalling.
                let more_after_one = offset + 1 < total_count;
                let next_off = if more_after_one {
                    Some(offset + 1)
                } else {
                    None
                };
                let fitted = fit_single_proposal_in_list(&prop, &|p_val| {
                    build(&[p_val], true, next_off)
                });
                packed.push(fitted);
                first_content_truncated = true;
            }
            hit_cap = true;
            break;
        }
    }

    let more_after = offset + packed.len() < total_count;
    let truncated = hit_cap || first_content_truncated || more_after;
    let next_offset = if more_after {
        Some(offset + packed.len())
    } else {
        None
    };
    build(&packed, truncated, next_offset)
}

fn pack_list_live_full(notes: Vec<Note>, offset: usize, limit: usize) -> String {
    let total_count = notes.len();
    let window: Vec<Note> = notes.into_iter().skip(offset).take(limit).collect();

    let build = |packed: &[Value], truncated: bool, next_offset: Option<usize>| -> String {
        serialize_compact(&json!({
            "count": packed.len(),
            "totalCount": total_count,
            "offset": offset,
            "nextOffset": next_offset,
            "truncated": truncated,
            "notes": packed
        }))
    };

    let mut packed: Vec<Value> = Vec::new();
    let mut hit_cap = false;
    let mut first_body_truncated = false;

    for note in window {
        let note_val = serde_json::to_value(&note).unwrap_or(Value::Null);
        packed.push(note_val);
        let more_after = offset + packed.len() < total_count;
        let candidate = build(
            &packed,
            more_after,
            if more_after {
                Some(offset + packed.len())
            } else {
                None
            },
        );
        if candidate.len() > MAX_INLINE_BYTES {
            packed.pop();
            if packed.is_empty() {
                // Single note exceeds cap: fit truncated body for this note so caller gets ID + preview + cursor.
                let more_after_one = offset + 1 < total_count;
                let next_off = if more_after_one { Some(offset + 1) } else { None };
                let truncated_note_val = fit_single_note_in_list(&note, &|n_val| {
                    build(&[n_val], true, next_off)
                });
                packed.push(truncated_note_val);
                first_body_truncated = true;
            }
            hit_cap = true;
            break;
        }
    }

    let more_after = offset + packed.len() < total_count;
    let truncated = hit_cap || first_body_truncated || more_after;
    let next_offset = if more_after {
        Some(offset + packed.len())
    } else {
        None
    };
    build(&packed, truncated, next_offset)
}

fn fit_single_note_in_list(note: &Note, make_envelope: &dyn Fn(Value) -> String) -> Value {
    let mut base = note.clone();
    let _meta_truncated = cap_note_metadata_fields(&mut base);
    base.body.clear();

    let mut lo = 0usize;
    let mut hi = note.body.len();
    let mut best_cut: Option<usize> = None;

    while lo <= hi {
        let mid = lo + (hi - lo) / 2;
        let cut = snap_utf8_floor(&note.body, mid);
        let mut clone = base.clone();
        clone.body = note.body[..cut].to_string();
        let mut val = serde_json::to_value(&clone).unwrap_or(Value::Null);
        if let Some(obj) = val.as_object_mut() {
            obj.insert("bodyTruncated".into(), json!(cut < note.body.len()));
            obj.insert("totalBodyBytes".into(), json!(note.body.len()));
        }
        let encoded = make_envelope(val);
        if encoded.len() <= MAX_INLINE_BYTES {
            best_cut = Some(cut);
            if mid == hi {
                break;
            }
            lo = mid + 1;
        } else {
            if mid == 0 {
                break;
            }
            hi = mid - 1;
        }
    }

    if best_cut.is_none() {
        let (capped_id, _) = cap_string_to_json_budget(&base.id, 256);
        base.id = capped_id;
    }
    let final_cut = best_cut.unwrap_or(0);
    let mut clone = base;
    clone.body = note.body[..final_cut].to_string();
    let mut val = serde_json::to_value(&clone).unwrap_or(Value::Null);
    if let Some(obj) = val.as_object_mut() {
        obj.insert("bodyTruncated".into(), json!(final_cut < note.body.len()));
        obj.insert("totalBodyBytes".into(), json!(note.body.len()));
    }
    val
}

fn pack_search_results(
    query: &str,
    results: Vec<engram_core::NoteSummary>,
    offset: usize,
    has_more_in_db: bool,
) -> String {
    let (echoed_query, query_truncated) =
        cap_string_to_json_budget(query, MAX_ECHOED_QUERY_JSON_BYTES);

    let build = |packed: &[Value], truncated: bool, next_offset: Option<usize>| -> String {
        serialize_compact(&json!({
            "query": echoed_query,
            "queryTruncated": query_truncated,
            "count": packed.len(),
            "offset": offset,
            "nextOffset": next_offset,
            "truncated": truncated,
            "results": packed
        }))
    };

    let total_page = results.len();
    let mut packed: Vec<Value> = Vec::new();
    let mut hit_cap = false;
    let mut item_truncated = false;

    for item in results {
        let val = serde_json::to_value(&item).unwrap_or(Value::Null);
        packed.push(val);
        let more = has_more_in_db || packed.len() < total_page;
        let next_off = if more {
            offset.checked_add(packed.len())
        } else {
            None
        };
        let candidate = build(&packed, more || query_truncated, next_off);
        if candidate.len() > MAX_INLINE_BYTES {
            packed.pop();
            if packed.is_empty() {
                let more_after_one = has_more_in_db || 1 < total_page;
                let single_next = if more_after_one {
                    offset.checked_add(1)
                } else {
                    None
                };
                let fitted = fit_single_summary_in_list(&item, &|s_val| {
                    build(&[s_val], true, single_next)
                });
                packed.push(fitted);
                item_truncated = true;
            }
            hit_cap = true;
            break;
        }
    }

    let more = has_more_in_db || packed.len() < total_page;
    let next_offset = if more {
        offset.checked_add(packed.len())
    } else {
        None
    };
    build(
        &packed,
        more || hit_cap || query_truncated || item_truncated,
        next_offset,
    )
}

fn pack_read_response(
    mut note: Note,
    proposals: Vec<Proposal>,
    offset: usize,
    max_bytes: Option<usize>,
) -> String {
    let full_body = std::mem::take(&mut note.body);
    let total_body_bytes = full_body.len();
    let start = snap_utf8_ceil(&full_body, offset);
    let remaining = &full_body[start..];
    let slice_cap = match max_bytes {
        Some(b) => {
            let floored = snap_utf8_floor(remaining, b);
            if floored == 0 && !remaining.is_empty() {
                snap_utf8_ceil(remaining, 1)
            } else {
                floored
            }
        }
        None => remaining.len(),
    };
    let candidate_body = &remaining[..slice_cap];

    // Cap metadata fields on UTF-8 boundaries so oversized frontmatter (e.g. 9 KB workspace)
    // can never violate MAX_INLINE_BYTES or starve body pagination.
    let metadata_truncated = cap_note_metadata_fields(&mut note);

    // Pack pending proposals within a bounded sub-budget so large proposal queues never starve the note body.
    let proposals_total = proposals.len();
    let mut packed_proposals: Vec<Value> = Vec::new();
    let mut proposals_bytes = 2usize;
    for p in proposals {
        let v = serde_json::to_value(&p).unwrap_or(Value::Null);
        let item_len = serialize_compact(&v).len() + 1;
        if !packed_proposals.is_empty() && proposals_bytes + item_len > MAX_PROPOSALS_IN_READ_BYTES {
            break;
        }
        if packed_proposals.is_empty() && item_len > MAX_PROPOSALS_IN_READ_BYTES {
            break;
        }
        proposals_bytes += item_len;
        packed_proposals.push(v);
    }

    let build_for = |base_note: &Note,
                     props: &[Value],
                     body_slice: &str,
                     cut: usize,
                     extra_truncated: bool|
     -> (String, Option<usize>) {
        let proposals_truncated = props.len() < proposals_total;
        let next = start + cut;
        let has_more = next < total_body_bytes;
        // Strict forward-progress invariant: ONLY emit nextOffset when next > offset (never stall).
        let next_offset = if has_more && cut > 0 && next > offset {
            Some(next)
        } else {
            None
        };
        let truncated = has_more || proposals_truncated || metadata_truncated || extra_truncated;
        let mut sliced_note = base_note.clone();
        sliced_note.body = body_slice.to_string();
        let encoded = serialize_compact(&json!({
            "note": sliced_note,
            "pendingProposals": props,
            "pendingProposalsTotal": proposals_total,
            "proposalsTruncated": proposals_truncated,
            "offset": start,
            "nextOffset": next_offset,
            "totalBodyBytes": total_body_bytes,
            "truncated": truncated
        }));
        (encoded, next_offset)
    };

    let search_best_fit =
        |base_note: &Note, props: &[Value]| -> Option<(usize, String, Option<usize>)> {
            // Fast path: full candidate slice fits under MAX_INLINE_BYTES.
            let (full_encoded, full_next) =
                build_for(base_note, props, candidate_body, candidate_body.len(), false);
            if full_encoded.len() <= MAX_INLINE_BYTES {
                return Some((candidate_body.len(), full_encoded, full_next));
            }

            // Binary search largest non-empty valid UTF-8 prefix of candidate_body that fits
            // within MAX_INLINE_BYTES (monotone over [first_char_len, candidate_body.len())).
            let first_char_len = candidate_body.chars().next().map_or(0, char::len_utf8);
            let mut best: Option<(usize, String, Option<usize>)> = None;
            if first_char_len > 0 {
                let mut lo = first_char_len;
                let mut hi = candidate_body.len();
                while lo <= hi {
                    let mid = lo + (hi - lo) / 2;
                    let cut = snap_utf8_floor(candidate_body, mid).max(first_char_len);
                    let (encoded, next_off) =
                        build_for(base_note, props, &candidate_body[..cut], cut, false);
                    if encoded.len() <= MAX_INLINE_BYTES {
                        best = Some((cut, encoded, next_off));
                        if mid == hi {
                            break;
                        }
                        lo = mid + 1;
                    } else {
                        if mid <= first_char_len {
                            break;
                        }
                        hi = mid - 1;
                    }
                }
            }
            if best.is_some() {
                return best;
            }

            // Fallback: check if empty body slice fits under MAX_INLINE_BYTES (nextOffset = None).
            let (empty_encoded, empty_next) = build_for(base_note, props, "", 0, false);
            if empty_encoded.len() <= MAX_INLINE_BYTES {
                Some((0, empty_encoded, empty_next))
            } else {
                None
            }
        };

    // Attempt 1: Fit candidate_body alongside packed_proposals.
    let mut best = search_best_fit(&note, &packed_proposals);

    // Attempt 2: If proposals squeezed best_cut == 0 on a non-empty body (or prevented fitting),
    // drop/trim packed_proposals from the back first so body makes strict forward progress.
    if !packed_proposals.is_empty()
        && (best.is_none()
            || (!candidate_body.is_empty() && best.as_ref().is_some_and(|(c, _, _)| *c == 0)))
    {
        let first_char_len = candidate_body.chars().next().map_or(0, char::len_utf8);
        while !packed_proposals.is_empty() {
            packed_proposals.pop();
            let (probe_encoded, _) = build_for(
                &note,
                &packed_proposals,
                &candidate_body[..first_char_len],
                first_char_len,
                false,
            );
            if probe_encoded.len() <= MAX_INLINE_BYTES {
                best = search_best_fit(&note, &packed_proposals);
                break;
            }
        }
        if best.is_none()
            || (!candidate_body.is_empty() && best.as_ref().is_some_and(|(c, _, _)| *c == 0))
        {
            best = search_best_fit(&note, &packed_proposals);
        }
    }

    if let Some((_cut, encoded, next_off)) = best {
        debug_assert!(encoded.len() <= MAX_INLINE_BYTES);
        debug_assert!(next_off.is_none_or(|n| n > offset));
        return encoded;
    }

    // Attempt 3 (extreme fallback, e.g. synthetic oversized note.id): cap remaining fields and
    // return nextOffset = None rather than violating MAX_INLINE_BYTES or stalling.
    let (capped_id, _) = cap_string_to_json_budget(&note.id, 256);
    note.id = capped_id;
    let (fallback_encoded, fallback_next) = build_for(&note, &[], "", 0, true);
    debug_assert!(fallback_encoded.len() <= MAX_INLINE_BYTES);
    debug_assert!(fallback_next.is_none());
    fallback_encoded
}

fn pack_propose_response(proposal: Proposal) -> String {
    let suppressed = proposal.status == ProposalStatus::Dismissed;
    let build = |p: &Proposal, truncated: bool| -> String {
        if suppressed {
            serialize_compact(&json!({
                "queued": false,
                "suppressed": true,
                "reason": "dismissed_cooldown_7d",
                "truncated": truncated,
                "proposal": p
            }))
        } else {
            serialize_compact(&json!({
                "queued": true,
                "truncated": truncated,
                "proposal": p
            }))
        }
    };
    let full = build(&proposal, false);
    if full.len() <= MAX_INLINE_BYTES {
        return full;
    }

    // Worst-case JSON escaping guard (e.g. 4096 escaped control chars)
    let mut lo = 0usize;
    let mut hi = proposal.content.len();
    let mut best_cut = 0usize;
    while lo <= hi {
        let mid = lo + (hi - lo) / 2;
        let cut = snap_utf8_floor(&proposal.content, mid);
        let mut p = proposal.clone();
        p.content = proposal.content[..cut].to_string();
        let encoded = build(&p, true);
        if encoded.len() <= MAX_INLINE_BYTES {
            best_cut = cut;
            if mid == hi {
                break;
            }
            lo = mid + 1;
        } else {
            if mid == 0 {
                break;
            }
            hi = mid - 1;
        }
    }
    let mut p = proposal;
    p.content = p.content[..best_cut].to_string();
    build(&p, true)
}

fn cap_markdown_resource(base_uri: &str, full_md: &str, offset: usize) -> String {
    let total = full_md.len();
    let start = snap_utf8_ceil(full_md, offset);
    let remaining = &full_md[start..];

    if remaining.len() <= MAX_INLINE_BYTES {
        return remaining.to_string();
    }

    let make_footer = |next_offset: usize| -> String {
        format!(
            "\n\n<!-- truncated: true | offset: {start} | next_offset: {next_offset} | total_bytes: {total} | next_uri: {base_uri}?offset={next_offset} -->\n"
        )
    };

    // Reserve exact upper-bound footer size (using total as max-digit placeholder)
    let worst_footer_len = make_footer(total).len();
    let body_budget = MAX_INLINE_BYTES.saturating_sub(worst_footer_len);
    let cut = snap_utf8_floor(remaining, body_budget);
    let next_offset = start + cut;
    let footer = make_footer(next_offset);

    let mut out = String::with_capacity(cut + footer.len());
    out.push_str(&remaining[..cut]);
    out.push_str(&footer);
    debug_assert!(out.len() <= MAX_INLINE_BYTES);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, Utc};
    use engram_core::{UpdateNotePatch, INDEX_DB_NAME};
    use std::fs;
    use tempfile::TempDir;

    fn call_tool(store: &VaultStore, name: &str, arguments: Value) -> Value {
        handle_request(
            store,
            &json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": {
                    "name": name,
                    "arguments": arguments
                }
            }),
        )
        .unwrap()
    }

    fn parse_tool_json(resp: &Value) -> Value {
        assert_eq!(resp["result"]["isError"], false, "unexpected tool error: {resp}");
        let text = resp["result"]["content"][0]["text"].as_str().unwrap();
        assert!(
            text.len() <= MAX_INLINE_BYTES,
            "tool response exceeded {MAX_INLINE_BYTES} B: got {} B",
            text.len()
        );
        serde_json::from_str(text).expect("tool output must be valid JSON")
    }

    #[test]
    fn schemas_remove_live_only_and_allow_private_and_align_limit() {
        let dir = TempDir::new().unwrap();
        let store = VaultStore::open(dir.path()).unwrap();
        let resp = handle_request(
            &store,
            &json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}),
        )
        .unwrap();
        let serialized = serde_json::to_string(&resp).unwrap();
        assert!(
            !serialized.contains("live_only"),
            "live_only must be completely absent from tools/list"
        );
        assert!(
            !serialized.contains("allow_private"),
            "allow_private must be completely absent from tools/list"
        );

        let tools = resp["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 7);
        let search = tools.iter().find(|t| t["name"] == "engram_search").unwrap();
        assert_eq!(search["inputSchema"]["properties"]["limit"]["minimum"], 1);
        assert_eq!(search["inputSchema"]["properties"]["limit"]["maximum"], 50);
    }

    #[test]
    fn wall5_full_privacy_matrix_across_all_tools_and_resources() {
        // Kills Mutant M2 (removing is_live_now guard in engram_propose_block) and audits all 5 tools + 2 resources.
        let dir = TempDir::new().unwrap();
        let store = VaultStore::open(dir.path()).unwrap();

        let live_note = store
            .create_note(
                Some("# Persistent Live\n\nCommon token ZEBRA_KEY and session.ts:84.\n".into()),
                Some("demo-ws".into()),
                true,
            )
            .unwrap();

        let eph_active = store
            .create_note(
                Some("# Ephemeral Active\n\nCommon token ZEBRA_KEY temporary.\n".into()),
                Some("demo-ws".into()),
                false,
            )
            .unwrap();
        let eph_active = store
            .update_note(
                &eph_active.id,
                UpdateNotePatch {
                    live: Some(false),
                    live_until: Some(Some((Utc::now() + Duration::minutes(15)).to_rfc3339())),
                    ..Default::default()
                },
            )
            .unwrap();

        let eph_expired = store
            .create_note(
                Some("# Ephemeral Expired\n\nCommon token ZEBRA_KEY expired secret.\n".into()),
                Some("demo-ws".into()),
                true,
            )
            .unwrap();
        store
            .add_proposal(
                &eph_expired.id,
                "local-seed",
                ProposalKind::Insight,
                "PRIVATE_WHISPER",
            )
            .unwrap();
        let eph_expired = store
            .update_note(
                &eph_expired.id,
                UpdateNotePatch {
                    live: Some(false),
                    live_until: Some(Some((Utc::now() - Duration::minutes(5)).to_rfc3339())),
                    ..Default::default()
                },
            )
            .unwrap();

        let clean_priv = store
            .create_note(
                Some("# Clean Private\n\nCommon token ZEBRA_KEY diary.\n".into()),
                None,
                true,
            )
            .unwrap();
        store
            .add_proposal(
                &clean_priv.id,
                "local-seed",
                ProposalKind::Insight,
                "PRIVATE_WHISPER",
            )
            .unwrap();
        let clean_priv = store
            .update_note(
                &clean_priv.id,
                UpdateNotePatch {
                    live: Some(false),
                    ..Default::default()
                },
            )
            .unwrap();

        // Seed disk-authored notes while Live so they carry a pre-existing whisper, then
        // transition each to its private on-disk representation (BOM / raw / indented YAML)
        // so engram_list_proposals is falsified AND direct add_proposal rejects them afterward.
        let bom_id = "bom_private_note";
        let raw_id = "raw_no_frontmatter";
        let indented_id = "indented_yaml_priv";
        for disk_id in [bom_id, raw_id, indented_id] {
            fs::write(
                dir.path().join(format!("{disk_id}.md")),
                format!("---\nid: {disk_id}\nlive: true\n---\n\n# Seed\n"),
            )
            .unwrap();
            store
                .add_proposal(disk_id, "local-seed", ProposalKind::Insight, "PRIVATE_WHISPER")
                .unwrap();
        }

        // UTF-8 BOM private note on disk
        fs::write(
            dir.path().join(format!("{bom_id}.md")),
            "\u{FEFF}---  \nid: bom_private_note\nlive: false\n--- \n\n# BOM Private\n\nCommon token ZEBRA_KEY bom secret.\n",
        )
        .unwrap();

        // Missing-frontmatter note on disk (must fail CLOSED)
        fs::write(
            dir.path().join(format!("{raw_id}.md")),
            "# Raw Private\n\nCommon token ZEBRA_KEY raw secret.\n",
        )
        .unwrap();

        // Indented YAML block scalar containing `  live: true` MUST remain private!
        fs::write(
            dir.path().join(format!("{indented_id}.md")),
            "---\nid: indented_yaml_priv\nlive: false\nnotes: |\n  live: true\n  live_until: \"2099-01-01T00:00:00Z\"\n---\n\n# Indented Secret\n\nCommon token ZEBRA_KEY indented secret.\n",
        )
        .unwrap();

        store.sync_from_disk().unwrap();

        let private_ids = [
            eph_expired.id.as_str(),
            clean_priv.id.as_str(),
            bom_id,
            raw_id,
            indented_id,
        ];
        for pid in &private_ids {
            assert_eq!(
                store.list_proposals(pid, None).unwrap().len(),
                1,
                "pre-existing whisper must survive Live->Local transition for {pid}"
            );
            assert!(
                matches!(
                    store.add_proposal(pid, "direct-bypass", ProposalKind::Insight, "DENIED"),
                    Err(VaultError::NoteNotLive(_))
                ),
                "VaultStore::add_proposal must enforce Wall 5 directly inside Immediate tx for {pid}"
            );
        }
        let live_ids = [live_note.id.as_str(), eph_active.id.as_str()];

        // 1. engram_list_live (both include_body=false and true)
        for include_body in [false, true] {
            let data = parse_tool_json(&call_tool(
                &store,
                "engram_list_live",
                json!({"include_body": include_body}),
            ));
            let returned: Vec<&str> = data["notes"]
                .as_array()
                .unwrap()
                .iter()
                .map(|n| n["id"].as_str().unwrap())
                .collect();
            assert_eq!(returned.len(), 2);
            for lid in &live_ids {
                assert!(returned.contains(lid));
            }
            for pid in &private_ids {
                assert!(!returned.contains(pid), "private note {pid} leaked in list_live");
            }
        }

        // 2. engram_search (even if caller injects legacy live_only=false!)
        let search_data = parse_tool_json(&call_tool(
            &store,
            "engram_search",
            json!({"query": "ZEBRA_KEY", "live_only": false}),
        ));
        let search_ids: Vec<&str> = search_data["results"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n["id"].as_str().unwrap())
            .collect();
        assert_eq!(search_ids.len(), 2);
        for pid in &private_ids {
            assert!(!search_ids.contains(pid), "private note {pid} leaked in search");
        }

        // 2b. Punctuated code search through MCP
        let code_search = parse_tool_json(&call_tool(
            &store,
            "engram_search",
            json!({"query": "session.ts:84"}),
        ));
        assert_eq!(code_search["count"], 1);
        assert_eq!(code_search["results"][0]["id"], live_note.id);

        // 3. engram_read (even if caller injects legacy allow_private=true!)
        for lid in &live_ids {
            let read_data = parse_tool_json(&call_tool(&store, "engram_read", json!({"note_id": lid})));
            assert_eq!(read_data["note"]["id"], *lid);
        }
        for pid in &private_ids {
            let resp = call_tool(
                &store,
                "engram_read",
                json!({"note_id": pid, "allow_private": true}),
            );
            assert_eq!(resp["result"]["isError"], true, "engram_read must reject {pid}");
        }

        // 4. engram_propose_block (directly kills Mutant M2!)
        for lid in &live_ids {
            let prop_data = parse_tool_json(&call_tool(
                &store,
                "engram_propose_block",
                json!({"note_id": lid, "content": "Live proposal", "kind": "task"}),
            ));
            assert_eq!(prop_data["queued"], true);
        }
        for pid in &private_ids {
            let before_count = store.list_proposals(pid, None).unwrap().len();
            let resp = call_tool(
                &store,
                "engram_propose_block",
                json!({"note_id": pid, "content": "Sneaky private proposal", "kind": "insight"}),
            );
            assert_eq!(resp["result"]["isError"], true, "propose_block must reject {pid}");
            let after_count = store.list_proposals(pid, None).unwrap().len();
            assert_eq!(
                before_count, after_count,
                "rejected propose_block must not insert proposal into {pid}"
            );
        }

        // 5. engram_list_proposals (previously unguarded!)
        for lid in &live_ids {
            let lp = parse_tool_json(&call_tool(
                &store,
                "engram_list_proposals",
                json!({"note_id": lid}),
            ));
            assert_eq!(lp["count"], 1);
        }
        for pid in &private_ids {
            let resp = call_tool(&store, "engram_list_proposals", json!({"note_id": pid}));
            assert_eq!(
                resp["result"]["isError"], true,
                "engram_list_proposals must reject private note {pid}"
            );
            let txt = resp["result"]["content"][0]["text"].as_str().unwrap();
            assert!(!txt.contains("PRIVATE_WHISPER"));
        }

        // 6. resources/list & engram://active
        let rlist = handle_request(
            &store,
            &json!({"jsonrpc":"2.0","id":2,"method":"resources/list","params":{}}),
        )
        .unwrap();
        let rlist_str = serde_json::to_string(&rlist).unwrap();
        for pid in &private_ids {
            assert!(!rlist_str.contains(pid), "private note {pid} leaked in resources/list");
        }

        let active = handle_request(
            &store,
            &json!({"jsonrpc":"2.0","id":3,"method":"resources/read","params":{"uri":"engram://active"}}),
        )
        .unwrap();
        let active_text = active["result"]["contents"][0]["text"].as_str().unwrap();
        assert!(active_text.contains("Persistent Live"));
        assert!(active_text.contains("Ephemeral Active"));
        assert!(!active_text.contains("Ephemeral Expired"));
        assert!(!active_text.contains("Clean Private"));
        assert!(!active_text.contains("BOM Private"));
        assert!(!active_text.contains("Raw Private"));

        // 7. resources/read engram://note/{id}
        for lid in &live_ids {
            let r = handle_request(
                &store,
                &json!({"jsonrpc":"2.0","id":4,"method":"resources/read","params":{"uri": format!("engram://note/{lid}")}}),
            )
            .unwrap();
            assert!(r.get("result").is_some());
        }
        for pid in &private_ids {
            let r = handle_request(
                &store,
                &json!({"jsonrpc":"2.0","id":5,"method":"resources/read","params":{"uri": format!("engram://note/{pid}")}}),
            )
            .unwrap();
            assert_eq!(
                r["error"]["code"], -32001,
                "engram://note/{pid} must return -32001 privacy error"
            );
        }
    }

    #[test]
    fn enforces_8800_byte_cap_and_cursor_pagination_across_tools_and_resources() {
        let dir = TempDir::new().unwrap();
        let store = VaultStore::open(dir.path()).unwrap();

        // Build a 22 KiB multibyte UTF-8 Live note
        let chunk = "Alpha βeta 日本語 🚀 line with \"quotes\" and\nnewlines.\n";
        let mut big_body = String::from("# Massive Spec Note\n\n");
        while big_body.len() < 22_000 {
            big_body.push_str(chunk);
        }
        let big_note = store
            .create_note(Some(big_body.clone()), Some("cap-ws".into()), true)
            .unwrap();

        // Add 15 large distinct proposals (~600 B each -> > 9 KiB total)
        for i in 0..15 {
            let content = format!("Proposal #{i:02}: {}", "details ".repeat(75));
            store
                .add_proposal(&big_note.id, "Antigravity", ProposalKind::Insight, &content)
                .unwrap();
        }

        // Add 10 more live notes so list_live and search have many entries
        for i in 0..10 {
            let body = format!("# Extra Live Note {i}\n\nAlpha keyword {}", "padding ".repeat(120));
            store.create_note(Some(body), Some("cap-ws".into()), true).unwrap();
        }

        // 1. engram_read pagination reassembles full body losslessly while staying <= 8,800 B per page
        let mut assembled = String::new();
        let mut offset = 0usize;
        let mut pages = 0usize;
        loop {
            let data = parse_tool_json(&call_tool(
                &store,
                "engram_read",
                json!({"note_id": big_note.id, "offset": offset}),
            ));
            let piece = data["note"]["body"].as_str().unwrap();
            assembled.push_str(piece);
            pages += 1;
            assert!(pages <= 10, "pagination failed to terminate");
            match data["nextOffset"].as_u64() {
                Some(next) => {
                    assert!(next as usize > offset, "cursor must make strict forward progress");
                    offset = next as usize;
                }
                None => break,
            }
        }
        assert!(pages >= 3, "22 KiB body should span at least 3 pages");
        assert_eq!(assembled, big_body);

        // 2. engram_list_live(include_body=true) stays <= 8,800 B and paginates
        let list_page = parse_tool_json(&call_tool(
            &store,
            "engram_list_live",
            json!({"include_body": true}),
        ));
        assert_eq!(list_page["truncated"], true);
        assert!(list_page["nextOffset"].is_u64());

        // 3. engram_search stays <= 8,800 B and clamps limit > 50 cleanly
        let search_page = parse_tool_json(&call_tool(
            &store,
            "engram_search",
            json!({"query": "Alpha", "limit": 999}),
        ));
        assert!(search_page["count"].as_u64().unwrap() <= 50);

        // 4. engram_list_proposals stays <= 8,800 B and visits all 15 proposals across pages
        let mut seen_props = 0usize;
        let mut p_offset = 0usize;
        loop {
            let p_page = parse_tool_json(&call_tool(
                &store,
                "engram_list_proposals",
                json!({"note_id": big_note.id, "offset": p_offset}),
            ));
            seen_props += p_page["proposals"].as_array().unwrap().len();
            match p_page["nextOffset"].as_u64() {
                Some(next) => p_offset = next as usize,
                None => break,
            }
        }
        assert_eq!(seen_props, 15);

        // 5. engram_propose_block stays <= 8,800 B even with heavily escaped 4096 B content
        let escaped_heavy = "\"\n\\".repeat(1300); // 3900 B raw -> ~7800 B JSON-escaped
        let _ = parse_tool_json(&call_tool(
            &store,
            "engram_propose_block",
            json!({"note_id": big_note.id, "content": escaped_heavy}),
        ));

        // 6. Resource engram://active stays <= 8,800 B and emits truncation metadata
        let res_active = handle_request(
            &store,
            &json!({"jsonrpc":"2.0","id":10,"method":"resources/read","params":{"uri":"engram://active"}}),
        )
        .unwrap();
        let active_txt = res_active["result"]["contents"][0]["text"].as_str().unwrap();
        assert!(active_txt.len() <= MAX_INLINE_BYTES);
        assert!(active_txt.contains("truncated: true"));

        // 7. Resource engram://note/{id} stays <= 8,800 B and supports ?offset= pagination
        let res_note = handle_request(
            &store,
            &json!({"jsonrpc":"2.0","id":11,"method":"resources/read","params":{"uri": format!("engram://note/{}", big_note.id)}}),
        )
        .unwrap();
        let note_txt = res_note["result"]["contents"][0]["text"].as_str().unwrap();
        assert!(note_txt.len() <= MAX_INLINE_BYTES);
        assert!(note_txt.contains("truncated: true"));

        let res_note_p2 = handle_request(
            &store,
            &json!({"jsonrpc":"2.0","id":12,"method":"resources/read","params":{"uri": format!("engram://note/{}?offset=8000", big_note.id)}}),
        )
        .unwrap();
        let note_txt2 = res_note_p2["result"]["contents"][0]["text"].as_str().unwrap();
        assert!(note_txt2.len() <= MAX_INLINE_BYTES);
        assert!(!note_txt2.is_empty());
    }

    #[test]
    fn steady_state_mcp_list_live_does_not_write_index_db() {
        let dir = TempDir::new().unwrap();
        let store = VaultStore::open(dir.path()).unwrap();
        store
            .create_note(Some("# Steady Note\n\nBody text.".into()), None, true)
            .unwrap();

        // Warm call
        let _ = parse_tool_json(&call_tool(
            &store,
            "engram_list_live",
            json!({"include_body": true}),
        ));

        let db_path = dir.path().join(INDEX_DB_NAME);
        let wal_path = dir.path().join(format!("{INDEX_DB_NAME}-wal"));
        let before_cc = fs::read(&db_path).unwrap()[24..28].to_vec();
        let before_wal = fs::read(&wal_path).unwrap_or_default();

        for _ in 0..3 {
            let res = parse_tool_json(&call_tool(
                &store,
                "engram_list_live",
                json!({"include_body": true}),
            ));
            assert_eq!(res["count"], 1);
        }

        let after_cc = fs::read(&db_path).unwrap()[24..28].to_vec();
        let after_wal = fs::read(&wal_path).unwrap_or_default();
        assert_eq!(before_cc, after_cc);
        assert_eq!(before_wal, after_wal);
    }

    #[test]
    fn update_note_patch_nullable_json_deserialization() {
        // Absent -> None; explicit null -> Some(None); value -> Some(Some(val))
        let p_absent: UpdateNotePatch = serde_json::from_value(json!({"live": false})).unwrap();
        assert_eq!(p_absent.live, Some(false));
        assert_eq!(p_absent.live_until, None);
        assert_eq!(p_absent.workspace, None);

        let p_null: UpdateNotePatch =
            serde_json::from_value(json!({"liveUntil": null, "workspace": null})).unwrap();
        assert_eq!(p_null.live_until, Some(None));
        assert_eq!(p_null.workspace, Some(None));

        let p_val: UpdateNotePatch = serde_json::from_value(
            json!({"liveUntil": "2026-12-08T12:00:00Z", "workspace": "engram"}),
        )
        .unwrap();
        assert_eq!(
            p_val.live_until,
            Some(Some("2026-12-08T12:00:00Z".to_string()))
        );
        assert_eq!(p_val.workspace, Some(Some("engram".to_string())));

        // Round-trip idempotence across all three tri-state regimes:
        // None ("leave untouched") must omit keys rather than emitting null (which would clear!).
        for orig in [
            UpdateNotePatch::default(),
            UpdateNotePatch {
                live: Some(false),
                ..Default::default()
            },
            UpdateNotePatch {
                live_until: Some(None),
                workspace: Some(None),
                ..Default::default()
            },
            UpdateNotePatch {
                body: Some("hi".into()),
                live: Some(true),
                live_until: Some(Some("2026-12-08T12:00:00Z".into())),
                workspace: Some(Some("engram".into())),
                pinned: Some(true),
            },
        ] {
            let wire = serde_json::to_string(&orig).unwrap();
            let rt: UpdateNotePatch = serde_json::from_str(&wire).unwrap();
            assert_eq!(rt, orig, "UpdateNotePatch round-trip mutated wire={wire}");
        }
        assert_eq!(serde_json::to_string(&UpdateNotePatch::default()).unwrap(), "{}");
    }

    #[test]
    fn caps_oversized_search_query_escaped_proposal_stall_and_resources_list() {
        let dir = TempDir::new().unwrap();
        let store = VaultStore::open(dir.path()).unwrap();

        let note = store
            .create_note(Some("# Target Note\n\nNormal body.".into()), Some("ws".into()), true)
            .unwrap();

        // 1. 9,000-byte search query (both ASCII and 6x JSON-expanding control chars) must stay <= 8,800 B without panicking
        for huge_query in ["a".repeat(9_000), "\u{0001}".repeat(9_000)] {
            let data = parse_tool_json(&call_tool(
                &store,
                "engram_search",
                json!({"query": huge_query}),
            ));
            assert_eq!(data["queryTruncated"], true);
            assert_eq!(data["count"], 0);
        }

        // 2. Single proposal <= 4,096 B raw that JSON-escapes to > 8,800 B (1,500 * \u0001 -> 9,000 B)
        //    must truncate cleanly and advance nextOffset instead of stalling at count=0, nextOffset=0!
        let escaped_ctrl_prop = "\u{0001}".repeat(1_500);
        store
            .add_proposal(&note.id, "Antigravity", ProposalKind::Insight, &escaped_ctrl_prop)
            .unwrap();
        store
            .add_proposal(&note.id, "Antigravity", ProposalKind::Task, "Second normal proposal")
            .unwrap();

        let mut seen_ids = Vec::new();
        let mut p_offset = 0usize;
        let mut saw_truncated_prop = false;
        let mut pages = 0usize;
        loop {
            let page = parse_tool_json(&call_tool(
                &store,
                "engram_list_proposals",
                json!({"note_id": note.id, "offset": p_offset}),
            ));
            let arr = page["proposals"].as_array().unwrap();
            assert!(!arr.is_empty(), "proposal pagination must never stall with count=0");
            for p in arr {
                seen_ids.push(p["id"].as_str().unwrap().to_string());
                if p.get("contentTruncated").and_then(Value::as_bool) == Some(true) {
                    saw_truncated_prop = true;
                }
            }
            pages += 1;
            assert!(pages <= 5, "proposal pagination must terminate cleanly");
            match page["nextOffset"].as_u64() {
                Some(next) => {
                    assert!(next as usize > p_offset, "nextOffset must strictly advance");
                    p_offset = next as usize;
                }
                None => break,
            }
        }
        assert_eq!(seen_ids.len(), 2);
        assert!(saw_truncated_prop, "oversized escaped proposal should report contentTruncated=true");

        // 3. resources/list with 100 Live notes stays <= 8,800 B per page and paginates via cursor/nextCursor
        for i in 0..99 {
            store
                .create_note(
                    Some(format!("# Resource Note {i:03}\n\nPreview details for pagination check {i:03}.\n")),
                    Some("cap-ws".into()),
                    true,
                )
                .unwrap();
        }
        let mut total_resources = 0usize;
        let mut cursor: Option<String> = None;
        let mut r_pages = 0usize;
        loop {
            let params = match &cursor {
                Some(c) => json!({"cursor": c}),
                None => json!({}),
            };
            let resp = handle_request(
                &store,
                &json!({"jsonrpc":"2.0","id":20,"method":"resources/list","params": params}),
            )
            .unwrap();
            let result = &resp["result"];
            let encoded = serde_json::to_string(result).unwrap();
            assert!(
                encoded.len() <= MAX_INLINE_BYTES,
                "resources/list page exceeded {MAX_INLINE_BYTES} B: {}",
                encoded.len()
            );
            let page_items = result["resources"].as_array().unwrap();
            assert!(!page_items.is_empty(), "resources/list page must make forward progress");
            total_resources += page_items.len();
            r_pages += 1;
            assert!(r_pages <= 20, "resources/list pagination must terminate");
            match result.get("nextCursor").and_then(Value::as_str) {
                Some(next) => cursor = Some(next.to_string()),
                None => break,
            }
        }
        assert!(r_pages >= 2, "103 resources must paginate across multiple <= 8,800 B pages");
        assert_eq!(total_resources, 103, "must visit engram://active + engram://ribbon + ui://engram/whispers.html + all 100 live notes");
    }

    #[test]
    fn test_engram_ribbon_resource_backward_compat_active_and_cli_propose() {
        let tmp = TempDir::new().unwrap();
        let store = VaultStore::open(tmp.path()).unwrap();

        let live_note = store
            .create_note(
                Some("# Sprint Hub\n\n#connectome #hippo\n- [ ] Ship Phase A\n- [x] Done\n- [ ] Verify".into()),
                Some("Hippo".into()),
                true,
            )
            .unwrap();
        let priv_note = store
            .create_note(
                Some("# Private Diary\n\n#secret\n- [ ] Hidden task".into()),
                Some("SecretWs".into()),
                false,
            )
            .unwrap();
        store
            .add_proposal(&live_note.id, "Antigravity", ProposalKind::Insight, "Existing whisper")
            .unwrap();

        // 1. engram://ribbon returns compact L0 header row strictly excluding private Local note
        let ribbon_resp = handle_request(
            &store,
            &json!({"jsonrpc":"2.0","id":30,"method":"resources/read","params":{"uri":"engram://ribbon"}}),
        )
        .unwrap();
        let ribbon_text = ribbon_resp["result"]["contents"][0]["text"].as_str().unwrap();
        assert!(ribbon_text.starts_with("id | title | workspace | tags | open_tasks | pending_whispers\n"));
        assert!(ribbon_text.contains(&live_note.id));
        assert!(ribbon_text.contains("Sprint Hub"));
        assert!(ribbon_text.contains("#connectome #hippo"));
        assert!(ribbon_text.contains("| 2 | 1\n"));
        assert!(!ribbon_text.contains(&priv_note.id), "Private Local note MUST never leak into engram://ribbon");

        // 2. engram://active remains 100% backward compatible
        let active_resp = handle_request(
            &store,
            &json!({"jsonrpc":"2.0","id":31,"method":"resources/read","params":{"uri":"engram://active"}}),
        )
        .unwrap();
        let active_text = active_resp["result"]["contents"][0]["text"].as_str().unwrap();
        assert!(active_text.contains("# Sprint Hub"));
        assert!(!active_text.contains("# Private Diary"));

        // 3. --cli propose targets workspace-matched Live note and skips private/missing workspaces cleanly
        let skip_priv = execute_cli_propose(&store, Some("SecretWs"), None, "insight", "Sleep", "Nope").unwrap();
        assert_eq!(skip_priv["queued"], false);
        assert_eq!(skip_priv["skipped"], true);
        assert_eq!(skip_priv["reason"], "no_matching_live_note");

        let skip_direct_priv = execute_cli_propose(&store, None, Some(&priv_note.id), "insight", "Sleep", "Nope").unwrap();
        assert_eq!(skip_direct_priv["queued"], false);
        assert_eq!(skip_direct_priv["skipped"], true);
        assert_eq!(skip_direct_priv["reason"], "note_not_found_or_not_live");

        // Wall 5 negative control: private Local note and missing note MUST emit byte-identical reason
        let skip_missing = execute_cli_propose(&store, None, Some("nonexistent-note-id-404"), "insight", "Sleep", "Nope").unwrap();
        assert_eq!(skip_missing["queued"], false);
        assert_eq!(skip_missing["skipped"], true);
        assert_eq!(skip_missing["reason"], skip_direct_priv["reason"]);
        assert_eq!(skip_missing["reason"], "note_not_found_or_not_live");

        let ok_prop = execute_cli_propose(&store, Some("Hippo"), None, "insight", "Sleep", "Verified micro-skill insight").unwrap();
        assert_eq!(ok_prop["queued"], true);
        assert_eq!(ok_prop["skipped"], false);
        assert_eq!(ok_prop["note_id"], live_note.id);
    }

    #[test]
    fn mcp_strictly_rejects_unknown_kind_and_status_with_32602() {
        let dir = TempDir::new().unwrap();
        let store = VaultStore::open(dir.path()).unwrap();
        let live_note = store
            .create_note(Some("# Enum Check\n\nBody.".into()), Some("engram".into()), true)
            .unwrap();

        // Unknown / empty / non-string `kind` in engram_propose_block MUST return JSON-RPC -32602
        for bad_kind in [json!("bogus"), json!(""), json!(123), json!(true)] {
            let resp = call_tool(
                &store,
                "engram_propose_block",
                json!({"note_id": live_note.id, "content": "Valid text", "kind": bad_kind}),
            );
            assert_eq!(
                resp["error"]["code"], -32602,
                "expected -32602 for bad kind {bad_kind:?}, got {resp}"
            );
        }
        assert!(
            store.list_proposals(&live_note.id, None).unwrap().is_empty(),
            "rejected invalid kind must not insert any proposal"
        );

        // Omitted or null `kind` defaults to insight; explicit valid kinds succeed
        let default_resp = parse_tool_json(&call_tool(
            &store,
            "engram_propose_block",
            json!({"note_id": live_note.id, "content": "Default kind item"}),
        ));
        assert_eq!(default_resp["proposal"]["kind"], "insight");

        let null_kind_resp = parse_tool_json(&call_tool(
            &store,
            "engram_propose_block",
            json!({"note_id": live_note.id, "content": "Null kind item", "kind": null}),
        ));
        assert_eq!(null_kind_resp["proposal"]["kind"], "insight");

        let task_resp = parse_tool_json(&call_tool(
            &store,
            "engram_propose_block",
            json!({"note_id": live_note.id, "content": "Explicit task", "kind": "TASK"}),
        ));
        assert_eq!(task_resp["proposal"]["kind"], "task");

        // Unknown / empty / non-string `status` in engram_list_proposals MUST return JSON-RPC -32602
        for bad_status in [json!("bogus"), json!(""), json!(42), json!(false)] {
            let resp = call_tool(
                &store,
                "engram_list_proposals",
                json!({"note_id": live_note.id, "status": bad_status}),
            );
            assert_eq!(
                resp["error"]["code"], -32602,
                "expected -32602 for bad status {bad_status:?}, got {resp}"
            );
        }

        // Omitted, null, and valid statuses succeed
        for valid_args in [
            json!({"note_id": live_note.id}),
            json!({"note_id": live_note.id, "status": null}),
            json!({"note_id": live_note.id, "status": "pending"}),
            json!({"note_id": live_note.id, "status": "ACCEPTED"}),
            json!({"note_id": live_note.id, "status": "dismissed"}),
        ] {
            let data = parse_tool_json(&call_tool(&store, "engram_list_proposals", valid_args));
            assert_eq!(data["noteId"], live_note.id);
        }

        // CLI propose also strictly rejects unknown kind
        assert!(execute_cli_propose(
            &store,
            None,
            Some(&live_note.id),
            "bogus",
            "Connectome",
            "Text"
        )
        .is_err());
    }

    #[test]
    fn cli_version_and_doctor_smoke_checks() {
        let ver = format_version_line();
        assert!(ver.starts_with("engram-mcp "), "unexpected version line: {ver}");
        assert!(ver.contains(SERVER_VERSION));

        let dir = TempDir::new().unwrap();
        let store = VaultStore::open(dir.path()).unwrap();
        let rc = run_cli_mode(&store, &["--cli".to_string(), "doctor".to_string()]);
        assert_eq!(rc, 0);

        let doc = build_doctor_json(&store);
        let sh = doc["source_hash"].as_str().expect("doctor source_hash");
        let csh = doc["core_source_hash"]
            .as_str()
            .expect("doctor core_source_hash");
        assert_eq!(sh.len(), 64);
        assert_eq!(csh.len(), 64);
        assert!(sh.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
        assert!(csh.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
        assert_eq!(sh, SOURCE_HASH);
        assert_eq!(csh, engram_core::CORE_SOURCE_HASH);
        assert!(SOURCE_HASH_MARKER.starts_with(SOURCE_HASH_MARKER_PREFIX));
        assert!(SOURCE_HASH_MARKER.ends_with('\0'));
    }

    #[test]
    fn mcp_app_resource_tools_and_absolute_wall5_invariants() {
        let dir = TempDir::new().unwrap();
        let store = VaultStore::open(dir.path()).unwrap();

        let live_note = store
            .create_note(
                Some("# Live Research Hub\n\n#radar #connectome\n- [ ] Check Gr(4,8)\nBody content visible.".into()),
                Some("Research".into()),
                true,
            )
            .unwrap();
        let private_note = store
            .create_note(
                Some("# Secret Diary\n\nTOP_SECRET_PRIVATE_BODY_9911".into()),
                Some("PrivateWs".into()),
                false,
            )
            .unwrap();
        let expired_note = store
            .create_note(
                Some("# Expired Ephemeral\n\nEXPIRED_SECRET_BODY_8822".into()),
                Some("Research".into()),
                false,
            )
            .unwrap();
        store
            .update_note(
                &expired_note.id,
                UpdateNotePatch {
                    live: Some(false),
                    live_until: Some(Some((Utc::now() - Duration::minutes(10)).to_rfc3339())),
                    ..Default::default()
                },
            )
            .unwrap();

        store
            .add_proposal(
                &live_note.id,
                "Radar",
                ProposalKind::Insight,
                "[Radar] RECORD_BEATEN Gr(4,8)_N32",
            )
            .unwrap();

        // 1. tools/list: verify engram_open_pane + engram_app_snapshot metadata AND zero note-body mutation tools (Absolute Wall 5)
        let list_resp = handle_request(
            &store,
            &json!({"jsonrpc":"2.0","id":101,"method":"tools/list","params":{}}),
        )
        .unwrap();
        let tools = list_resp["result"]["tools"].as_array().unwrap();
        let mut saw_open = false;
        let mut saw_snap = false;
        for tool in tools {
            let tname = tool["name"].as_str().unwrap();
            let low = tname.to_ascii_lowercase();
            for forbidden in ["accept", "dismiss", "update", "write", "edit", "delete", "create"] {
                assert!(
                    !low.contains(forbidden),
                    "Absolute Wall 5 violation: forbidden mutation tool exposed: {tname}"
                );
            }
            if tname == "engram_open_pane" {
                saw_open = true;
                assert_eq!(tool["_meta"]["ui"]["resourceUri"], MCP_APP_RESOURCE_URI);
                let eps = tool["_meta"]["com.google.antigravity/ui"]["entrypoints"]
                    .as_array()
                    .unwrap();
                assert_eq!(eps.len(), 2);
                assert_eq!(eps[0]["type"], "aux_pane");
                assert_eq!(eps[0]["hideFloatingComposer"], true);
                assert_eq!(eps[1]["type"], "global");
            }
            if tname == "engram_app_snapshot" {
                saw_snap = true;
                assert_eq!(tool["_meta"]["ui"]["visibility"], json!(["app"]));
            }
        }
        assert!(saw_open, "tools/list must expose engram_open_pane");
        assert!(saw_snap, "tools/list must expose engram_app_snapshot");

        // 2. resources/read ui://engram/whispers.html: MIME, non-empty, <= 512 KiB, zero external script/link tags
        let res_resp = handle_request(
            &store,
            &json!({"jsonrpc":"2.0","id":102,"method":"resources/read","params":{"uri": MCP_APP_RESOURCE_URI}}),
        )
        .unwrap();
        let item = &res_resp["result"]["contents"][0];
        assert_eq!(item["uri"], MCP_APP_RESOURCE_URI);
        assert_eq!(item["mimeType"], MCP_APP_MIME_TYPE);
        assert_eq!(item["_meta"]["ui"]["prefersBorder"], false);
        let html = item["text"].as_str().unwrap();
        assert!(!html.is_empty() && html.contains("<!doctype html>"));
        assert!(
            html.len() <= MAX_MCP_APP_HTML_BYTES,
            "MCP App HTML exceeded {MAX_MCP_APP_HTML_BYTES} B: {}",
            html.len()
        );
        let lower_html = html.to_ascii_lowercase();
        assert!(!lower_html.contains("src=\"http://") && !lower_html.contains("src=\"https://"));
        assert!(!lower_html.contains("href=\"http://") && !lower_html.contains("href=\"https://"));

        // 3. engram_open_pane returns lean <= 4 KiB trajectory payload with {} empty args
        let open_resp = call_tool(&store, "engram_open_pane", json!({}));
        assert_eq!(open_resp["result"]["isError"], false);
        let open_text = open_resp["result"]["content"][0]["text"].as_str().unwrap();
        let open_sc = &open_resp["result"]["structuredContent"];
        assert!(open_text.len() <= MAX_OPEN_PANE_BYTES);
        assert!(serialize_compact(open_sc).len() <= MAX_OPEN_PANE_BYTES);
        assert_eq!(open_sc["liveCount"], 1);
        assert_eq!(open_sc["pendingProposalCount"], 1);

        // 4. engram_app_snapshot hydrates Live notes & pending whispers while excluding private/expired notes
        let snap_resp = call_tool(&store, "engram_app_snapshot", json!({}));
        assert_eq!(snap_resp["result"]["isError"], false);
        let snap_sc = &snap_resp["result"]["structuredContent"];
        let snap_encoded = serialize_compact(snap_sc);
        assert!(snap_encoded.len() <= MAX_APP_SNAPSHOT_BYTES);
        assert_eq!(snap_sc["liveCount"], 1);
        assert_eq!(snap_sc["totalPendingProposals"], 1);
        assert_eq!(snap_sc["wall5ReadOnly"], true);
        assert_eq!(snap_sc["selectedNote"]["id"], live_note.id);
        assert_eq!(snap_sc["allPendingProposals"][0]["source"], "Radar");
        assert!(!snap_encoded.contains("TOP_SECRET_PRIVATE_BODY_9911"));
        assert!(!snap_encoded.contains("EXPIRED_SECRET_BODY_8822"));
        assert!(!snap_encoded.contains(&private_note.id));
        assert!(!snap_encoded.contains(&expired_note.id));

        // 5. Uniform privacy rejection on private, expired, and unknown note_id (zero existence oracle)
        for tool_name in ["engram_open_pane", "engram_app_snapshot"] {
            let r_priv = call_tool(&store, tool_name, json!({"note_id": private_note.id}));
            let r_exp = call_tool(&store, tool_name, json!({"note_id": expired_note.id}));
            let r_miss = call_tool(&store, tool_name, json!({"note_id": "nonexistent-note-id"}));
            for r in [&r_priv, &r_exp, &r_miss] {
                assert_eq!(r["result"]["isError"], true, "{tool_name} must reject non-Live/missing note");
                assert_eq!(
                    r["result"]["content"][0]["text"],
                    "Note not found or not Live.",
                    "{tool_name} must use uniform rejection text"
                );
            }
        }

        // 6. Strict -32602 rejection on invalid proposal_status
        let bad_st = call_tool(
            &store,
            "engram_app_snapshot",
            json!({"proposal_status": "bogus"}),
        );
        assert_eq!(bad_st["error"]["code"], -32602);
    }

    #[test]
    fn wave2a_plus_queue_extraction_stage_invariant_hash_and_wall5_isolation() {
        let tmp = tempfile::tempdir().unwrap();
        let store = VaultStore::open(tmp.path()).unwrap();

        let live_body = concat!(
            "# Breakthrough Frontier Queue\n\n",
            "- [ ] #needle [P1] Test Leech n=17 glued section — kill if G > 0.068\n",
            "- [ ] #p0 #implement Tighten Gr(4,8) N=32 KKT solver\n",
            "- [ ] #certify Close Lean lemma in lattice_quantizer_frontier\n",
            "- [x] Completed baseline task\n",
            "```markdown\n",
            "- [ ] #p0 Ignored fenced code example\n",
            "```\n"
        );
        let live_note = store
            .create_note(Some(live_body.into()), Some("Research".into()), true)
            .unwrap();
        let _private_note = store
            .create_note(
                Some("# Private\n- [ ] #p0 SECRET_PRIVATE_TASK_7744\n".into()),
                Some("Research".into()),
                false,
            )
            .unwrap();

        // Hash stability across stage + priority promotion (#needle [P1] -> #implement [P0])
        let (_, _, h_before) =
            parse_task_stage_and_priority("#needle [P1] Test Leech n=17 glued section — kill if G > 0.068");
        let (st_after, pr_after, h_after) =
            parse_task_stage_and_priority("#implement [P0]   Test Leech n=17 glued section — kill if G > 0.068");
        assert_eq!(h_before, h_after, "taskHash must stay invariant across stage/priority promotion");
        assert_eq!(st_after, "implement");
        assert_eq!(pr_after, Some(0));

        // Attach a pending [Needle:<hash>] verdict whisper and a dismissed [Run:<hash>] whisper
        let needle_src = format!("Antigravity · Needle:{h_before}");
        let needle_content =
            format!("[Needle:{h_before}] PROMOTE -> #implement: survived 2s Z3 + graveyard check");
        let needle_prop = store
            .add_proposal(
                &live_note.id,
                &needle_src,
                ProposalKind::Insight,
                &needle_content,
            )
            .unwrap();
        let (_, _, h_impl) =
            parse_task_stage_and_priority("#p0 #implement Tighten Gr(4,8) N=32 KKT solver");
        let run_src = format!("Antigravity · Run:{h_impl}");
        let run_content = format!("[Run:{h_impl}] Implemented KKT refinement, all tests green.");
        let run_prop = store
            .add_proposal(&live_note.id, &run_src, ProposalKind::Insight, &run_content)
            .unwrap();
        store.dismiss_proposal(&run_prop.id).unwrap();

        // engram_open_pane exposes openTaskCount excluding private & fenced tasks
        let open_resp = call_tool(&store, "engram_open_pane", json!({}));
        assert_eq!(open_resp["result"]["isError"], false);
        assert_eq!(open_resp["result"]["structuredContent"]["openTaskCount"], 3);

        // engram_app_snapshot sorts by priority (P0 first), correlates hashes read-only, and excludes private tasks
        let snap_resp = call_tool(&store, "engram_app_snapshot", json!({}));
        assert_eq!(snap_resp["result"]["isError"], false);
        let sc = &snap_resp["result"]["structuredContent"];
        let encoded = serialize_compact(sc);
        assert!(!encoded.contains("SECRET_PRIVATE_TASK_7744"));
        assert!(!serialize_compact(&sc["allOpenTasks"]).contains("Ignored fenced code example"));
        assert!(!serialize_compact(&sc["selectedNoteTasks"]).contains("Ignored fenced code example"));
        assert_eq!(sc["totalOpenTasks"], 3);
        let tasks = sc["allOpenTasks"].as_array().unwrap();
        assert_eq!(tasks.len(), 3);

        // 1st task: P0 #implement (with dismissed Run:<hash>)
        assert_eq!(tasks[0]["priority"], 0);
        assert_eq!(tasks[0]["stage"], "implement");
        assert_eq!(tasks[0]["hash"], h_impl);
        assert_eq!(tasks[0]["runStatus"], "dismissed");
        assert_eq!(tasks[0]["runProposalId"], run_prop.id);

        // 2nd task: P1 #needle (with pending Needle:<hash>)
        assert_eq!(tasks[1]["priority"], 1);
        assert_eq!(tasks[1]["stage"], "needle");
        assert_eq!(tasks[1]["hash"], h_before);
        assert_eq!(tasks[1]["needleStatus"], "pending");
        assert_eq!(tasks[1]["needleProposalId"], needle_prop.id);

        // 3rd task: untagged priority #certify
        assert_eq!(tasks[2]["priority"], Value::Null);
        assert_eq!(tasks[2]["stage"], "certify");

        // selectedNoteTasks matches line order for selected live note
        assert_eq!(sc["selectedNoteTasks"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn wave2a_hardening_csp_uniform_wall5_snapshot_notes_cap_and_7d_cooldown() {
        let tmp = tempfile::tempdir().unwrap();
        let store = VaultStore::open(tmp.path()).unwrap();

        let live = store
            .create_note(
                Some("# Live Hub\n\nVisible content.".into()),
                Some("Research".into()),
                true,
            )
            .unwrap();
        let priv_note = store
            .create_note(
                Some("# Private Vault\n\nSUPER_SECRET_BODY_4455".into()),
                Some("Private".into()),
                false,
            )
            .unwrap();

        // 1. Explicit empty-domain _meta.ui.csp in BOTH resources/list and resources/read
        let expected_csp = json!({
            "connectDomains": [],
            "resourceDomains": [],
            "frameDomains": [],
            "baseUriDomains": []
        });
        let rlist = handle_request(
            &store,
            &json!({"jsonrpc":"2.0","id":201,"method":"resources/list","params":{}}),
        )
        .unwrap();
        let app_entry = rlist["result"]["resources"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["uri"] == MCP_APP_RESOURCE_URI)
            .expect("ui://engram/whispers.html in resources/list");
        assert_eq!(app_entry["_meta"]["ui"]["csp"], expected_csp);

        let rread = handle_request(
            &store,
            &json!({"jsonrpc":"2.0","id":202,"method":"resources/read","params":{"uri": MCP_APP_RESOURCE_URI}}),
        )
        .unwrap();
        assert_eq!(
            rread["result"]["contents"][0]["_meta"]["ui"]["csp"],
            expected_csp
        );

        // 2. Uniform Wall-5 rejection ("Note not found or not Live.") with zero existence oracle
        //    across ALL note-targeted tools and resources/read engram://note/<id>.
        for target_id in [priv_note.id.as_str(), "nonexistent-note-id-9999"] {
            for (tool, args) in [
                ("engram_read", json!({"note_id": target_id})),
                (
                    "engram_propose_block",
                    json!({"note_id": target_id, "content": "Hello"}),
                ),
                ("engram_list_proposals", json!({"note_id": target_id})),
                ("engram_open_pane", json!({"note_id": target_id})),
                ("engram_app_snapshot", json!({"note_id": target_id})),
            ] {
                let resp = call_tool(&store, tool, args);
                assert_eq!(
                    resp["result"]["isError"], true,
                    "{tool} must return isError=true for {target_id}"
                );
                assert_eq!(
                    resp["result"]["content"][0]["text"], WALL5_NOT_LIVE_ERR,
                    "{tool} must return uniform Wall-5 message for {target_id}"
                );
            }

            let res_note = handle_request(
                &store,
                &json!({"jsonrpc":"2.0","id":203,"method":"resources/read","params":{"uri": format!("engram://note/{target_id}")}}),
            )
            .unwrap();
            assert_eq!(res_note["error"]["code"], -32001);
            assert_eq!(res_note["error"]["message"], WALL5_NOT_LIVE_ERR);
        }

        // 3. Dismissed whisper 7-day suppression through engram_propose_block & CLI propose
        let p_first = parse_tool_json(&call_tool(
            &store,
            "engram_propose_block",
            json!({"note_id": live.id, "content": "Check   duplicate\twhisper", "kind": "insight"}),
        ));
        assert_eq!(p_first["queued"], true);
        let pid = p_first["proposal"]["id"].as_str().unwrap();
        store.dismiss_proposal(pid).unwrap();

        let p_suppressed = parse_tool_json(&call_tool(
            &store,
            "engram_propose_block",
            json!({"note_id": live.id, "content": "CHECK DUPLICATE WHISPER", "kind": "insight"}),
        ));
        assert_eq!(p_suppressed["queued"], false);
        assert_eq!(p_suppressed["suppressed"], true);
        assert_eq!(p_suppressed["reason"], "dismissed_cooldown_7d");
        assert_eq!(p_suppressed["proposal"]["id"], pid);

        let cli_suppressed = execute_cli_propose(
            &store,
            None,
            Some(&live.id),
            "insight",
            "Connectome",
            "check duplicate whisper",
        )
        .unwrap();
        assert_eq!(cli_suppressed["queued"], false);
        assert_eq!(cli_suppressed["skipped"], true);
        assert_eq!(cli_suppressed["reason"], "dismissed_cooldown_7d");

        // 4. Snapshot 256 KiB cap trims `filtered_notes` cleanly when 50 notes exceed 256 KiB total
        let big_vault_dir = tempfile::tempdir().unwrap();
        let big_store = VaultStore::open(big_vault_dir.path()).unwrap();
        // Single shared 6.5 KiB workspace name keeps `workspaces` to 1 entry (~6.5 KiB) while
        // 50 `notes` entries total > 330 KiB, directly exercising `filtered_notes` trimming.
        let shared_long_ws = format!("ws-{}", "X".repeat(6_500));
        for i in 0..50 {
            let body = format!("# Stress Note #{i:02}\n\nSummary body {i}");
            big_store
                .create_note(Some(body), Some(shared_long_ws.clone()), true)
                .unwrap();
        }
        let big_snap = call_tool(&big_store, "engram_app_snapshot", json!({}));
        assert_eq!(big_snap["result"]["isError"], false);
        let sc = &big_snap["result"]["structuredContent"];
        let encoded = serialize_compact(sc);
        assert!(
            encoded.len() <= MAX_APP_SNAPSHOT_BYTES,
            "snapshot exceeded 256 KiB cap: {} B",
            encoded.len()
        );
        assert_eq!(sc["notesTruncated"], true);
        assert!(sc["notes"].as_array().unwrap().len() < 50);
    }

    #[test]
    fn wave3c_cli_status_ref_tags_wall5_negative_control_and_zero_db_writes() {
        use engram_core::{INDEX_DB_NAME, MAX_PENDING_PROPOSALS_PER_NOTE};
        use std::fs;

        let tmp = tempfile::tempdir().unwrap();
        let store = VaultStore::open(tmp.path()).unwrap();

        let live = store
            .create_note(
                Some("# Live Status Hub\n\nVisible content.".into()),
                Some("Research".into()),
                true,
            )
            .unwrap();
        let priv_note = store
            .create_note(
                Some("# Top Secret Private Title 999\n\nPRIVATE_SECRET_BODY_5511".into()),
                Some("SecretWs".into()),
                true,
            )
            .unwrap();

        let p_acc = store
            .add_proposal(&live.id, "Radar", ProposalKind::Insight, "Accept me [ref:acc_tag]")
            .unwrap();
        store.accept_proposal(&p_acc.id).unwrap();

        let p_dis = store
            .add_proposal(&live.id, "Radar", ProposalKind::Insight, "Dismiss me [ref:dis_tag]")
            .unwrap();
        store.dismiss_proposal(&p_dis.id).unwrap();

        let p_evict = store
            .add_proposal(&live.id, "Radar", ProposalKind::Insight, "Evict me [ref:evict_tag]")
            .unwrap();
        // Fill per-note pending cap so oldest proposal (p_evict, earliest UUIDv7/created) is evicted.
        for i in 0..MAX_PENDING_PROPOSALS_PER_NOTE {
            store
                .add_proposal(&live.id, "Radar", ProposalKind::Task, &format!("Cap fill #{i}"))
                .unwrap();
        }
        let p_pend = store
            .add_proposal(&live.id, "Radar", ProposalKind::Insight, "Still pending [ref:pend_tag]")
            .unwrap();

        // Attach proposal to priv_note while Live, then toggle priv_note to Private Local.
        store
            .add_proposal(
                &priv_note.id,
                "Radar",
                ProposalKind::Insight,
                "Private proposal [ref:secret_priv_tag]",
            )
            .unwrap();
        store
            .update_note(
                &priv_note.id,
                UpdateNotePatch {
                    live: Some(false),
                    ..Default::default()
                },
            )
            .unwrap();

        // Snapshot DB change counter + WAL bytes BEFORE strictly read-only CLI status query.
        let db_path = tmp.path().join(INDEX_DB_NAME);
        let wal_path = tmp.path().join(format!("{INDEX_DB_NAME}-wal"));
        let before_header = fs::read(&db_path).unwrap();
        let before_cc = before_header[24..28].to_vec();
        let before_wal = fs::read(&wal_path).unwrap_or_default();

        // Verify read-only subcommand detection & repeated/comma-separated CLI args.
        let cli_args: Vec<String> = vec![
            "--cli".into(),
            "status".into(),
            "--vault".into(),
            tmp.path().to_string_lossy().to_string(),
            "--ref-tags".into(),
            "pend_tag,acc_tag,dis_tag".into(),
            "--ref-tags=evict_tag".into(),
            "--ref-tags".into(),
            "secret_priv_tag,missing_404_tag".into(),
        ];
        assert!(is_cli_readonly_command(&cli_args));

        let ro_store = VaultStore::open_readonly(tmp.path());
        assert_eq!(run_cli_mode(&ro_store, &cli_args), 0);

        let val = execute_cli_status(
            &ro_store,
            &[
                "pend_tag".into(),
                "acc_tag".into(),
                "dis_tag".into(),
                "evict_tag".into(),
                "secret_priv_tag".into(),
                "missing_404_tag".into(),
            ],
        )
        .unwrap();

        let encoded = serialize_compact(&val);
        assert_eq!(val["ok"], true);
        let statuses = &val["statuses"];
        assert_eq!(statuses["pend_tag"]["status"], "pending");
        assert_eq!(statuses["pend_tag"]["proposal_id"], p_pend.id);
        assert!(statuses["pend_tag"]["updated_at"].is_string());

        assert_eq!(statuses["acc_tag"]["status"], "accepted");
        assert_eq!(statuses["acc_tag"]["proposal_id"], p_acc.id);
        assert!(statuses["acc_tag"]["updated_at"].is_string());

        assert_eq!(statuses["dis_tag"]["status"], "dismissed");
        assert_eq!(statuses["dis_tag"]["proposal_id"], p_dis.id);
        assert!(statuses["dis_tag"]["updated_at"].is_string());

        assert_eq!(statuses["evict_tag"]["status"], "evicted");
        assert_eq!(statuses["evict_tag"]["proposal_id"], p_evict.id);
        assert!(statuses["evict_tag"]["updated_at"].is_string());

        // Wall-5 Negative Control: Private note's ref_tag MUST emit byte-identical output
        // as a completely nonexistent ref_tag, with ZERO note titles/bodies/IDs leaked!
        assert_eq!(
            serialize_compact(&statuses["secret_priv_tag"]),
            serialize_compact(&statuses["missing_404_tag"])
        );
        assert_eq!(statuses["secret_priv_tag"], json!({"status": "not_found"}));
        assert!(!encoded.contains("Top Secret Private Title 999"));
        assert!(!encoded.contains("PRIVATE_SECRET_BODY_5511"));
        assert!(!encoded.contains(&priv_note.id));
        assert!(!encoded.contains(&live.id));

        // Zero DB writes check
        let after_header = fs::read(&db_path).unwrap();
        let after_wal = fs::read(&wal_path).unwrap_or_default();
        assert_eq!(before_cc, &after_header[24..28], "CLI status must perform 0 DB writes");
        assert_eq!(before_wal, after_wal, "CLI status must not touch SQLite WAL");
    }

    #[test]
    fn cli_list_live_enforces_wall5_and_caps_body_at_32kib() {
        let tmp = tempfile::tempdir().unwrap();
        let store = VaultStore::open(tmp.path()).unwrap();

        // 1. Persistent Live note in Research workspace with oversized (>32 KiB) multi-byte UTF-8 body
        let mut big_body = String::from(
            "# Live Research Note #mesh #needle\n- [ ] Verify BORSUK-62 #needle [P0]\n- [ ] Certify witness #certify\n",
        );
        while big_body.len() <= MAX_CLI_LIST_LIVE_BODY_BYTES + 2048 {
            big_body.push_str("αβγδεζηθ 0123456789 payload chunk\n");
        }
        let live_note = store
            .create_note(Some(big_body), Some("Research".to_string()), true)
            .unwrap();
        store
            .update_note(
                &live_note.id,
                UpdateNotePatch {
                    pinned: Some(true),
                    ..Default::default()
                },
            )
            .unwrap();

        // 2. Active ephemeral Live note (live=false, future live_until) in General workspace
        let future_until = engram_core::compute_live_until_rfc3339(60);
        let ephemeral_live = store
            .create_note(
                Some("# Active Ephemeral Note\nEphemeral active body #mesh".to_string()),
                Some("General".to_string()),
                false,
            )
            .unwrap();
        store
            .update_note(
                &ephemeral_live.id,
                UpdateNotePatch {
                    live: Some(false),
                    live_until: Some(Some(future_until)),
                    ..Default::default()
                },
            )
            .unwrap();

        // 3. Private note (live=false, pinned=true) mentioning BORSUK-62 and #needle — MUST NOT LEAK
        let priv_note = store
            .create_note(
                Some("# TOP_SECRET_PRIVATE_TITLE\nPRIVATE_BODY_SECRET_999 BORSUK-62 #needle #mesh\n- [ ] Private task #needle".to_string()),
                Some("Research".to_string()),
                false,
            )
            .unwrap();
        store
            .update_note(
                &priv_note.id,
                UpdateNotePatch {
                    pinned: Some(true),
                    ..Default::default()
                },
            )
            .unwrap();

        // 4. Expired ephemeral note (live=false, past live_until) — MUST NOT LEAK
        let expired_note = store
            .create_note(
                Some("# EXPIRED_SECRET_TITLE\nEXPIRED_BODY_SECRET_777 BORSUK-62 #needle".to_string()),
                Some("Research".to_string()),
                false,
            )
            .unwrap();
        store
            .update_note(
                &expired_note.id,
                UpdateNotePatch {
                    live: Some(false),
                    live_until: Some(Some("2020-01-01T00:00:00Z".to_string())),
                    ..Default::default()
                },
            )
            .unwrap();

        // Compact listing (include_body = false): strictly 2 active live notes, no body field, zero leakage
        let compact_val = execute_cli_list_live(&store, None, false).unwrap();
        let compact_str = serialize_compact(&compact_val);
        assert_eq!(compact_val["ok"], true);
        assert_eq!(compact_val["count"], 2);
        let notes = compact_val["notes"].as_array().unwrap();
        assert_eq!(notes.len(), 2);
        let ids: BTreeSet<&str> = notes.iter().filter_map(|n| n["id"].as_str()).collect();
        assert!(ids.contains(live_note.id.as_str()));
        assert!(ids.contains(ephemeral_live.id.as_str()));
        assert!(!ids.contains(priv_note.id.as_str()));
        assert!(!ids.contains(expired_note.id.as_str()));
        assert!(!compact_str.contains("TOP_SECRET_PRIVATE_TITLE"));
        assert!(!compact_str.contains("PRIVATE_BODY_SECRET_999"));
        assert!(!compact_str.contains("EXPIRED_SECRET_TITLE"));
        assert!(!compact_str.contains("EXPIRED_BODY_SECRET_777"));
        assert!(!compact_str.contains(&priv_note.id));
        assert!(!compact_str.contains(&expired_note.id));
        for n in notes {
            assert!(n.get("body").is_none());
            assert!(n["updated_utc"].is_string());
            assert!(n["tags"].is_array());
            assert!(n["tasks"].is_array());
        }

        // Workspace-filtered listing with --include-body: strictly Research live note, body <= 32 KiB
        let full_val = execute_cli_list_live(&store, Some("Research"), true).unwrap();
        let full_str = serialize_compact(&full_val);
        assert_eq!(full_val["ok"], true);
        assert_eq!(full_val["count"], 1);
        let research_notes = full_val["notes"].as_array().unwrap();
        assert_eq!(research_notes[0]["id"], live_note.id);
        assert_eq!(research_notes[0]["pinned"], true);
        assert_eq!(research_notes[0]["body_truncated"], true);
        let body = research_notes[0]["body"].as_str().unwrap();
        assert!(body.len() <= MAX_CLI_LIST_LIVE_BODY_BYTES);
        assert!(body.contains("Verify BORSUK-62"));
        let tasks = research_notes[0]["tasks"].as_array().unwrap();
        assert_eq!(tasks.len(), 2);
        assert_eq!(tasks[0]["stage"], "needle");
        assert_eq!(tasks[0]["priority"], 0);
        assert!(!full_str.contains("PRIVATE_BODY_SECRET_999"));
        assert!(!full_str.contains("EXPIRED_BODY_SECRET_777"));

        // CLI dispatcher smoke check
        let args: Vec<String> = vec![
            "--cli".into(),
            "list-live".into(),
            "--workspace".into(),
            "Research".into(),
            "--include-body".into(),
        ];
        assert_eq!(run_cli_mode(&store, &args), 0);

        // Wall 3: +0 B MCP schema change (strictly 7 existing Engram MCP tools, zero CLI tool leaks)
        let tools_val = handle_tools_list();
        let tool_names: BTreeSet<&str> = tools_val["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        assert_eq!(tool_names.len(), 7);
        assert!(!tool_names.contains("engram_cli_list_live"));
    }

    #[test]
    fn engram_b1_mcp_and_cli_close_ntfs_case_oracle_frontmatter_oracle_and_phantom_rows() {
        let dir = TempDir::new().unwrap();
        let store = VaultStore::open(dir.path()).unwrap();

        fs::write(
            dir.path().join("SecretRoadmap.md"),
            "---\nid: SecretRoadmap\nlive: false\n---\n\n# Secret Roadmap\n\nTOP_SECRET_ROADMAP_999\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("NoIdLive.md"),
            "---\nlive: true\n---\n\n# NoId Live Note\n\nVisible exact-case body.\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("CopiedSecret.md"),
            "---\nid: OriginalSecretId\nlive: false\n---\n\n# Copied Secret\n\nSECRET_COPY_888\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("CopiedLive.md"),
            "---\nid: OriginalLiveId\nlive: true\n---\n\n# Copied Live\n\nLIVE_COPY_777\n",
        )
        .unwrap();
        store.sync_from_disk().unwrap();

        let db_path = dir.path().join(INDEX_DB_NAME);
        let wal_path = dir.path().join(format!("{INDEX_DB_NAME}-wal"));
        let before_cc = fs::read(&db_path).unwrap()[24..28].to_vec();
        let before_wal = fs::read(&wal_path).unwrap_or_default();

        // Capture byte-exact baselines for "doesnotexist" across all MCP tools, resources/read, and CLI propose.
        let baseline_tools = [
            ("engram_read", call_tool(&store, "engram_read", json!({"note_id": "doesnotexist"}))),
            (
                "engram_propose_block",
                call_tool(
                    &store,
                    "engram_propose_block",
                    json!({"note_id": "doesnotexist", "content": "Probe"}),
                ),
            ),
            (
                "engram_list_proposals",
                call_tool(&store, "engram_list_proposals", json!({"note_id": "doesnotexist"})),
            ),
            (
                "engram_open_pane",
                call_tool(&store, "engram_open_pane", json!({"note_id": "doesnotexist"})),
            ),
            (
                "engram_app_snapshot",
                call_tool(&store, "engram_app_snapshot", json!({"note_id": "doesnotexist"})),
            ),
        ];
        let baseline_resource = handle_request(
            &store,
            &json!({"jsonrpc":"2.0","id":77,"method":"resources/read","params":{"uri":"engram://note/doesnotexist"}}),
        )
        .unwrap();
        let baseline_cli =
            execute_cli_propose(&store, None, Some("doesnotexist"), "insight", "Agent", "Probe")
                .unwrap();

        for probe_id in ["secretroadmap", "noidlive", "CopiedSecret", "CopiedLive"] {
            for (tool_name, baseline) in &baseline_tools {
                let args = if *tool_name == "engram_propose_block" {
                    json!({"note_id": probe_id, "content": "Probe"})
                } else {
                    json!({"note_id": probe_id})
                };
                let resp = call_tool(&store, tool_name, args);
                let resp_str = serialize_compact(&resp);
                assert_eq!(
                    resp_str,
                    serialize_compact(baseline),
                    "{tool_name}({probe_id}) must match doesnotexist byte-for-byte"
                );
                assert!(!resp_str.contains("SecretRoadmap"));
                assert!(!resp_str.contains("OriginalSecretId"));
                assert!(!resp_str.contains("OriginalLiveId"));
            }

            let res_resp = handle_request(
                &store,
                &json!({"jsonrpc":"2.0","id":77,"method":"resources/read","params":{"uri": format!("engram://note/{probe_id}")}}),
            )
            .unwrap();
            assert_eq!(
                serialize_compact(&res_resp),
                serialize_compact(&baseline_resource),
                "resources/read(engram://note/{probe_id}) must match doesnotexist byte-for-byte"
            );

            let cli_resp =
                execute_cli_propose(&store, None, Some(probe_id), "insight", "Agent", "Probe")
                    .unwrap();
            assert_eq!(cli_resp["queued"], baseline_cli["queued"]);
            assert_eq!(cli_resp["skipped"], baseline_cli["skipped"]);
            assert_eq!(cli_resp["reason"], baseline_cli["reason"]);
            assert_eq!(cli_resp["reason"], "note_not_found_or_not_live");
            let cli_str = serialize_compact(&cli_resp);
            assert!(!cli_str.contains("SecretRoadmap"));
            assert!(!cli_str.contains("OriginalSecretId"));
            assert!(!cli_str.contains("OriginalLiveId"));
        }

        // Verify zero SQLite mutations and zero phantom rows after all probes.
        let after_cc = fs::read(&db_path).unwrap()[24..28].to_vec();
        let after_wal = fs::read(&wal_path).unwrap_or_default();
        assert_eq!(before_cc, after_cc, "probes must not modify .index.db");
        assert_eq!(before_wal, after_wal, "probes must not modify .index.db-wal");

        let live_list = parse_tool_json(&call_tool(&store, "engram_list_live", json!({})));
        let live_ids: Vec<&str> = live_list["notes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n["id"].as_str().unwrap())
            .collect();
        assert_eq!(
            live_ids,
            vec!["NoIdLive"],
            "querying 'noidlive' must not insert a phantom duplicate row"
        );

        // Hard-negative 1: exact-case Live note works across all tools + resource + CLI propose.
        let ok_read = parse_tool_json(&call_tool(&store, "engram_read", json!({"note_id": "NoIdLive"})));
        assert_eq!(ok_read["note"]["id"], "NoIdLive");
        let ok_prop = parse_tool_json(&call_tool(
            &store,
            "engram_propose_block",
            json!({"note_id": "NoIdLive", "content": "Exact-case whisper"}),
        ));
        assert_eq!(ok_prop["queued"], true);
        let ok_list_p = parse_tool_json(&call_tool(
            &store,
            "engram_list_proposals",
            json!({"note_id": "NoIdLive"}),
        ));
        assert_eq!(ok_list_p["count"], 1);
        let ok_pane = call_tool(&store, "engram_open_pane", json!({"note_id": "NoIdLive"}));
        assert_eq!(ok_pane["result"]["isError"], false);
        assert_eq!(ok_pane["result"]["structuredContent"]["selectedNoteId"], "NoIdLive");
        let ok_res = handle_request(
            &store,
            &json!({"jsonrpc":"2.0","id":78,"method":"resources/read","params":{"uri":"engram://note/NoIdLive"}}),
        )
        .unwrap();
        assert!(ok_res["result"]["contents"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Visible exact-case body."));
        let ok_cli =
            execute_cli_propose(&store, None, Some("NoIdLive"), "task", "Agent", "CLI exact-case")
                .unwrap();
        assert_eq!(ok_cli["queued"], true);

        // Hard-negative 2: syntactically invalid path-traversal / empty IDs are still rejected cleanly.
        for bad_id in ["../evil", ""] {
            let r_read = call_tool(&store, "engram_read", json!({"note_id": bad_id}));
            assert_eq!(r_read["error"]["code"], -32000, "engram_read must reject {bad_id:?}");
            let r_prop = call_tool(
                &store,
                "engram_propose_block",
                json!({"note_id": bad_id, "content": "Nope"}),
            );
            assert_eq!(
                r_prop["error"]["code"], -32000,
                "engram_propose_block must reject {bad_id:?}"
            );
            let r_lp = call_tool(&store, "engram_list_proposals", json!({"note_id": bad_id}));
            assert_eq!(
                r_lp["error"]["code"], -32000,
                "engram_list_proposals must reject {bad_id:?}"
            );
            let r_res = handle_request(
                &store,
                &json!({"jsonrpc":"2.0","id":79,"method":"resources/read","params":{"uri": format!("engram://note/{bad_id}")}}),
            )
            .unwrap();
            assert_eq!(
                r_res["error"]["code"], -32000,
                "resources/read must reject {bad_id:?}"
            );
        }
        let r_pane_bad = call_tool(&store, "engram_open_pane", json!({"note_id": "../evil"}));
        assert_eq!(r_pane_bad["error"]["code"], -32000);
        assert!(execute_cli_propose(&store, None, Some("../evil"), "insight", "Agent", "Nope").is_err());
    }

    #[test]
    fn engram_b2_oversized_metadata_8800b_cap_and_strict_forward_pagination() {
        let dir = TempDir::new().unwrap();
        let store = VaultStore::open(dir.path()).unwrap();

        // 1. Live note on disk with a 9,000+ byte UTF-8 workspace and 14 KiB multibyte body.
        let huge_ws = "ws-🚀-".repeat(1_300); // > 9,000 UTF-8 bytes
        assert!(huge_ws.len() > 9_000);
        let body_chunk = "Body line αβγ 日本語 🚀 with \"quotes\" and\nnewlines.\n";
        let mut big_body = String::from("# Huge Workspace Live Note\n\n");
        while big_body.len() < 14_000 {
            big_body.push_str(body_chunk);
        }
        fs::write(
            dir.path().join("BigWsLive.md"),
            format!(
                "---\nid: BigWsLive\nlive: true\nworkspace: \"{huge_ws}\"\n---\n\n{big_body}"
            ),
        )
        .unwrap();
        store.sync_from_disk().unwrap();

        for i in 0..5 {
            store
                .add_proposal(
                    "BigWsLive",
                    "Antigravity",
                    ProposalKind::Insight,
                    &format!("Whisper #{i} {}", "detail ".repeat(40)),
                )
                .unwrap();
        }

        // engram_read stays <= 8,800 B on every page, caps workspace <= 256 B JSON, and reassembles body losslessly.
        let mut assembled = String::new();
        let mut offset = 0usize;
        let mut pages = 0usize;
        loop {
            let page = parse_tool_json(&call_tool(
                &store,
                "engram_read",
                json!({"note_id": "BigWsLive", "offset": offset}),
            ));
            let ws_val = page["note"]["workspace"].as_str().unwrap();
            assert!(
                serialize_compact(&json!(ws_val)).len() <= MAX_NOTE_WORKSPACE_JSON_BYTES,
                "workspace must be capped <= {MAX_NOTE_WORKSPACE_JSON_BYTES} JSON bytes"
            );
            let piece = page["note"]["body"].as_str().unwrap();
            assert!(!piece.is_empty(), "non-empty remaining body must make forward progress");
            assembled.push_str(piece);
            pages += 1;
            assert!(pages <= 10, "BigWsLive pagination failed to terminate");
            match page["nextOffset"].as_u64() {
                Some(next) => {
                    assert!(
                        next as usize > offset,
                        "nextOffset ({next}) must strictly exceed offset ({offset})"
                    );
                    offset = next as usize;
                }
                None => break,
            }
        }
        assert!(pages >= 2);
        assert_eq!(assembled, big_body);

        // engram_list_live (both include_body=false and include_body=true) and engram_search stay <= 8,800 B.
        for include_body in [false, true] {
            let list_data = parse_tool_json(&call_tool(
                &store,
                "engram_list_live",
                json!({"include_body": include_body}),
            ));
            assert_eq!(list_data["count"], 1);
            let ws_listed = list_data["notes"][0]["workspace"].as_str().unwrap();
            assert!(serialize_compact(&json!(ws_listed)).len() <= MAX_NOTE_WORKSPACE_JSON_BYTES);
        }
        let search_data = parse_tool_json(&call_tool(
            &store,
            "engram_search",
            json!({"query": "Huge Workspace"}),
        ));
        assert_eq!(search_data["count"], 1);
        assert!(
            search_data["nextOffset"].is_null(),
            "single capped search hit with 0 remaining rows must not emit phantom nextOffset"
        );
        assert_eq!(search_data["truncated"], true);

        // Extreme offsets (> i64::MAX and u64::MAX) must never wrap negative in SQLite or panic.
        for huge_off in [(i64::MAX as u64) + 1, u64::MAX] {
            let huge_search = parse_tool_json(&call_tool(
                &store,
                "engram_search",
                json!({"query": "Huge Workspace", "offset": huge_off}),
            ));
            assert_eq!(huge_search["count"], 0);
            assert!(huge_search["nextOffset"].is_null());
            let huge_list = parse_tool_json(&call_tool(
                &store,
                "engram_list_live",
                json!({"offset": huge_off}),
            ));
            assert_eq!(huge_list["count"], 0);
            assert!(huge_list["nextOffset"].is_null());
        }

        // 2. Direct pack_read_response tests: oversized title/file_path, proposal squeeze, and non-stalling fallback.
        let make_synth_note = |id: String, title: String, ws: Option<String>, file_path: String, body: String| Note {
            id,
            title,
            body,
            live: true,
            live_until: None,
            workspace: ws,
            pinned: false,
            created: "2026-12-14T10:00:00Z".into(),
            updated: "2026-12-14T10:00:00Z".into(),
            file_path,
            pending_proposals: 0,
        };

        // 2a. Oversized workspace + title + file_path (all 9,000 B multibyte) stay <= 8,800 B and advance.
        let synth_meta = make_synth_note(
            "meta-big".into(),
            "T🚀".repeat(2_000),
            Some("W🚀".repeat(2_000)),
            "C:\\dir\\".repeat(1_500),
            "Hello world! ".repeat(800),
        );
        let resp_meta = pack_read_response(synth_meta, vec![], 0, None);
        assert!(resp_meta.len() <= MAX_INLINE_BYTES);
        let val_meta: Value = serde_json::from_str(&resp_meta).unwrap();
        assert!(
            serialize_compact(&val_meta["note"]["workspace"]).len() <= MAX_NOTE_WORKSPACE_JSON_BYTES
        );
        assert!(serialize_compact(&val_meta["note"]["title"]).len() <= MAX_NOTE_TITLE_JSON_BYTES);
        assert!(
            serialize_compact(&val_meta["note"]["filePath"]).len()
                <= MAX_NOTE_FILE_PATH_JSON_BYTES
        );
        assert!(val_meta["nextOffset"].as_u64().unwrap() > 0);

        // 2b. Proposals squeeze best_cut == 0 -> pack_read_response drops proposals first so body advances!
        let mut squeeze_note = make_synth_note(
            "k".repeat(6_600),
            "Squeeze".into(),
            Some("ws".into()),
            "squeeze.md".into(),
            "Body must advance past proposals!".into(),
        );
        squeeze_note.pending_proposals = 2;
        let squeeze_props = vec![
            Proposal {
                id: "p1".into(),
                note_id: "k".into(),
                source: "Agent".into(),
                kind: ProposalKind::Insight,
                content: "A".repeat(1_000),
                status: ProposalStatus::Pending,
                created: "2026-12-14T10:00:00Z".into(),
            },
            Proposal {
                id: "p2".into(),
                note_id: "k".into(),
                source: "Agent".into(),
                kind: ProposalKind::Insight,
                content: "B".repeat(1_000),
                status: ProposalStatus::Pending,
                created: "2026-12-14T10:00:00Z".into(),
            },
        ];
        let resp_squeeze = pack_read_response(squeeze_note, squeeze_props, 0, None);
        assert!(resp_squeeze.len() <= MAX_INLINE_BYTES);
        let val_squeeze: Value = serde_json::from_str(&resp_squeeze).unwrap();
        assert_eq!(
            val_squeeze["note"]["body"].as_str().unwrap(),
            "Body must advance past proposals!"
        );
        assert_eq!(val_squeeze["proposalsTruncated"], true);
        assert_eq!(val_squeeze["nextOffset"], Value::Null);

        // 2c. Cannot fit >= 1 char even after capping metadata & dropping proposals -> nextOffset MUST be null (never stall).
        let base_probe_len = pack_read_response(
            make_synth_note("z".into(), "T".into(), None, "f".into(), "".into()),
            vec![],
            0,
            None,
        )
        .len();
        let exact_pad = MAX_INLINE_BYTES.saturating_sub(base_probe_len);
        let tight_id = "z".repeat(1 + exact_pad);
        let tight_note = make_synth_note(
            tight_id.clone(),
            "T".into(),
            None,
            "f".into(),
            "\u{0001} cannot fit 6-byte escaped char".into(),
        );
        let resp_tight = pack_read_response(tight_note, vec![], 0, None);
        assert!(resp_tight.len() <= MAX_INLINE_BYTES);
        let val_tight: Value = serde_json::from_str(&resp_tight).unwrap();
        assert_eq!(val_tight["note"]["id"], tight_id);
        assert_eq!(val_tight["note"]["body"], "");
        assert_eq!(val_tight["nextOffset"], Value::Null);
        assert_eq!(val_tight["truncated"], true);

        // 2d. Extreme synthetic > 8,800 B id fallback still obeys <= 8,800 B and nextOffset = null.
        let extreme_note = make_synth_note(
            "x".repeat(9_500),
            "T".into(),
            None,
            "f".into(),
            "Some body".into(),
        );
        let resp_extreme = pack_read_response(extreme_note, vec![], 0, None);
        assert!(resp_extreme.len() <= MAX_INLINE_BYTES);
        let val_extreme: Value = serde_json::from_str(&resp_extreme).unwrap();
        assert_eq!(val_extreme["nextOffset"], Value::Null);
        assert_eq!(val_extreme["truncated"], true);

        // 3. Hard-negative: normal note with short metadata is NOT marked truncated and paginates normally.
        let normal = store
            .create_note(
                Some("# Normal Note\n\nShort clean body.\n".into()),
                Some("engram".into()),
                true,
            )
            .unwrap();
        let normal_read = parse_tool_json(&call_tool(
            &store,
            "engram_read",
            json!({"note_id": normal.id}),
        ));
        assert_eq!(normal_read["truncated"], false);
        assert_eq!(normal_read["nextOffset"], Value::Null);
        assert_eq!(normal_read["note"]["workspace"], "engram");
        assert_eq!(normal_read["note"]["body"], "# Normal Note\n\nShort clean body.\n");
    }

    #[test]
    fn wave9a2_cli_readonly_commands_and_fail_closed_unknown_flags() {
        let tmp = tempfile::tempdir().unwrap();
        let uncreated_vault = tmp.path().join("never_created_vault");

        // 1. list-live, list_live, status, and doctor are strictly read-only commands; propose is not
        assert!(is_cli_readonly_command(&[
            "--cli".into(),
            "list-live".into(),
            "--include-body".into(),
        ]));
        assert!(is_cli_readonly_command(&["--cli".into(), "list_live".into()]));
        assert!(is_cli_readonly_command(&["--cli".into(), "doctor".into()]));
        assert!(is_cli_readonly_command(&[
            "--cli".into(),
            "status".into(),
            "--ref-tags".into(),
            "a,b".into(),
        ]));
        assert!(!is_cli_readonly_command(&[
            "--cli".into(),
            "propose".into(),
            "--content".into(),
            "hi".into(),
        ]));

        // 2. Running list-live and doctor on an open_readonly vault performs 0 writes and 0 dir creations
        let ro_missing = VaultStore::open_readonly(&uncreated_vault);
        assert_eq!(
            run_cli_mode(&ro_missing, &["--cli".into(), "doctor".into()]),
            0
        );
        assert_eq!(
            run_cli_mode(
                &ro_missing,
                &["--cli".into(), "list-live".into(), "--include-body".into()]
            ),
            0
        );
        assert!(
            !uncreated_vault.exists(),
            "readonly doctor/list-live must never create vault directory"
        );

        // 3. Running list-live on a populated vault produces 0 DB/WAL mutations and exposes readonly: true
        let vault = tmp.path().join("vault");
        let rw = VaultStore::open(&vault).unwrap();
        let live = rw
            .create_note(Some("# Live RO Check\n\nBody.".into()), Some("Research".into()), true)
            .unwrap();
        let db_path = vault.join(".index.db");
        let wal_path = vault.join(".index.db-wal");
        let before_header = fs::read(&db_path).unwrap();
        let before_cc = before_header[24..28].to_vec();
        let before_wal = fs::read(&wal_path).unwrap_or_default();

        let ro = VaultStore::open_readonly(&vault);
        let val = execute_cli_list_live(&ro, Some("Research"), true).unwrap();
        assert_eq!(val["ok"], true);
        assert_eq!(val["readonly"], true);
        assert_eq!(val["count"], 1);
        assert_eq!(val["notes"][0]["id"], live.id);

        let after_header = fs::read(&db_path).unwrap();
        let after_wal = fs::read(&wal_path).unwrap_or_default();
        assert_eq!(before_cc, &after_header[24..28], "list-live must perform 0 DB writes");
        assert_eq!(before_wal, after_wal, "list-live must not mutate WAL");

        // 4. Unknown CLI flags and malformed flag arguments fail closed (exit 2, naming offending flag)
        let bad_flag_err = parse_cli_args(&[
            "--cli".into(),
            "list-live".into(),
            "--totally-unknown-flag".into(),
        ])
        .unwrap_err();
        assert!(
            bad_flag_err.contains("--totally-unknown-flag"),
            "error must name offending flag: {bad_flag_err}"
        );
        assert_eq!(
            run_cli_mode(
                &ro,
                &[
                    "--cli".into(),
                    "list-live".into(),
                    "--totally-unknown-flag".into(),
                ]
            ),
            2
        );
        assert_eq!(
            run_cli_mode(
                &ro,
                &["--cli".into(), "list-live".into(), "--workspace".into()]
            ),
            2
        );
        assert_eq!(
            run_cli_mode(
                &ro,
                &[
                    "--cli".into(),
                    "list-live".into(),
                    "--include-body=maybe".into(),
                ]
            ),
            2
        );
        assert_eq!(
            run_cli_mode(
                &ro,
                &[
                    "--cli".into(),
                    "list-live".into(),
                    "unexpected-extra-positional".into(),
                ]
            ),
            2
        );
    }

    #[test]
    fn scan_top_level_flags_skips_option_values_without_hijack() {
        // Payload values containing `--version`, `-V`, `--vault=...`, or `--cli` must NOT hijack top-level flags.
        let args: Vec<String> = vec![
            "--cli",
            "propose",
            "--content",
            "--version",
            "--author",
            "--vault=/evil/hijack",
            "--workspace",
            "-V",
            "--vault",
            "/real/vault",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        let flags = scan_top_level_flags(&args);
        assert!(!flags.show_version);
        assert!(flags.is_cli);
        assert_eq!(flags.vault_dir, Some(PathBuf::from("/real/vault")));

        // Direct `--version` and `-V` flags still work cleanly.
        assert!(scan_top_level_flags(&["--version".into()]).show_version);
        assert!(scan_top_level_flags(&["-V".into()]).show_version);

        // Vault directory literally named `--version` or `--cli` does not flip boolean flags.
        let weird_vault = scan_top_level_flags(&["--vault".into(), "--version".into()]);
        assert!(!weird_vault.show_version);
        assert!(!weird_vault.is_cli);
        assert_eq!(weird_vault.vault_dir, Some(PathBuf::from("--version")));

        // Missing value at end of args does not panic; parse_cli_args rejects it cleanly.
        let dangling = vec!["--cli".to_string(), "propose".to_string(), "--content".to_string()];
        let dangling_flags = scan_top_level_flags(&dangling);
        assert!(dangling_flags.is_cli);
        assert!(!dangling_flags.show_version);
        assert!(parse_cli_args(&dangling).is_err());
    }

    #[test]
    fn extract_open_markdown_tasks_handles_4_backtick_fences_and_single_line_inline_code() {
        let body = concat!(
            "# Plan\n",
            "````markdown\n",
            "```bash\n",
            "echo hi\n",
            "```\n",
            "- [ ] hidden-inside-4-backtick-fence\n",
            "````\n",
            "- [ ] visible-after-4-backtick-fence\n",
            "```a``b```\n",
            "- [ ] visible-after-single-line-inline-code\n",
            "```rust\n",
            "```not-a-closing-fence\n",
            "- [ ] hidden-inside-3-backtick-fence\n",
            "```   \n",
            "- [ ] visible-after-3-backtick-fence\n",
        );
        let tasks = extract_open_markdown_tasks(body);
        let texts: Vec<&str> = tasks.iter().map(|t| t.text.as_str()).collect();
        assert_eq!(
            texts,
            vec![
                "visible-after-4-backtick-fence",
                "visible-after-single-line-inline-code",
                "visible-after-3-backtick-fence",
            ]
        );
    }
}
