use engram_core::{Note, Proposal, ProposalKind, ProposalStatus, VaultError, VaultStore};
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};
use std::path::PathBuf;

const DEFAULT_PROTOCOL_VERSION: &str = "2025-03-26";
const SERVER_NAME: &str = "engram";
const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");
const MAX_INLINE_BYTES: usize = 8_800;
const MAX_SEARCH_LIMIT: usize = 50;
const MAX_LIST_LIMIT: usize = 50;
const MAX_PROPOSALS_IN_READ_BYTES: usize = 2_400;
const MAX_ECHOED_QUERY_JSON_BYTES: usize = 512;

fn format_version_line() -> String {
    format!("{SERVER_NAME}-mcp {SERVER_VERSION}")
}

fn main() {
    let cli_args: Vec<String> = std::env::args().skip(1).collect();
    if cli_args.iter().any(|a| a == "--version" || a == "-V") {
        println!("{}", format_version_line());
        return;
    }

    let vault_dir = parse_vault_dir_from_slice(&cli_args);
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

    if cli_args.iter().any(|a| a == "--cli") {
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

fn parse_vault_dir_from_slice(args: &[String]) -> Option<PathBuf> {
    let mut i = 0usize;
    while i < args.len() {
        let arg = &args[i];
        if let Some(val) = arg.strip_prefix("--vault=") {
            if !val.trim().is_empty() {
                return Some(PathBuf::from(val.trim()));
            }
        } else if arg == "--vault" {
            if let Some(val) = args.get(i + 1) {
                if !val.trim().is_empty() {
                    return Some(PathBuf::from(val.trim()));
                }
            }
            i += 1;
        }
        i += 1;
    }
    None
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
            Ok(proposal) => Ok(json!({
                "queued": true,
                "skipped": false,
                "note_id": nid,
                "proposal": proposal
            })),
            Err(VaultError::NoteNotLive(_)) => Ok(json!({
                "queued": false,
                "skipped": true,
                "reason": "note_is_local_private",
                "note_id": nid
            })),
            Err(VaultError::NoteNotFound(_)) => Ok(json!({
                "queued": false,
                "skipped": true,
                "reason": "note_not_found",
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

fn run_cli_mode(store: &VaultStore, args: &[String]) -> i32 {
    let mut subcmd = String::new();
    let mut workspace: Option<String> = None;
    let mut note_id: Option<String> = None;
    let mut kind = "insight".to_string();
    let mut author = "Connectome".to_string();
    let mut content = String::new();

    let mut i = 0usize;
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "--cli" => {}
            "--vault" => {
                i += 1;
            }
            _ if a.starts_with("--vault=") => {}
            "--workspace" => {
                i += 1;
                if let Some(v) = args.get(i) {
                    workspace = Some(v.clone());
                }
            }
            _ if a.starts_with("--workspace=") => {
                workspace = Some(a.trim_start_matches("--workspace=").to_string());
            }
            "--note-id" => {
                i += 1;
                if let Some(v) = args.get(i) {
                    note_id = Some(v.clone());
                }
            }
            _ if a.starts_with("--note-id=") => {
                note_id = Some(a.trim_start_matches("--note-id=").to_string());
            }
            "--kind" => {
                i += 1;
                if let Some(v) = args.get(i) {
                    kind = v.clone();
                }
            }
            _ if a.starts_with("--kind=") => {
                kind = a.trim_start_matches("--kind=").to_string();
            }
            "--author" => {
                i += 1;
                if let Some(v) = args.get(i) {
                    author = v.clone();
                }
            }
            _ if a.starts_with("--author=") => {
                author = a.trim_start_matches("--author=").to_string();
            }
            "--content" => {
                i += 1;
                if let Some(v) = args.get(i) {
                    content = v.clone();
                }
            }
            _ if a.starts_with("--content=") => {
                content = a.trim_start_matches("--content=").to_string();
            }
            other if !other.starts_with('-') && subcmd.is_empty() => {
                subcmd = other.to_ascii_lowercase();
            }
            _ => {}
        }
        i += 1;
    }

    match subcmd.as_str() {
        "doctor" => {
            let info = json!({
                "ok": true,
                "name": format!("{SERVER_NAME}-mcp"),
                "version": SERVER_VERSION,
                "protocolVersion": DEFAULT_PROTOCOL_VERSION,
                "vault": store.root().to_string_lossy(),
            });
            println!("{}", serialize_compact(&info));
            0
        }
        "propose" => match execute_cli_propose(
            store,
            workspace.as_deref(),
            note_id.as_deref(),
            &kind,
            &author,
            &content,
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
            eprintln!("Usage: engram-mcp [--version] | --cli doctor [--vault <dir>] | --cli propose [--vault <dir>] [--workspace <ws>] [--note-id <id>] [--kind insight|task|link|cleanup|title] [--author <name>] --content <text>");
            2
        }
    }
}

fn extract_ribbon_tags(body: &str) -> String {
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
                    if tags.len() >= 4 {
                        break;
                    }
                }
            }
        }
    }
    if tags.is_empty() {
        "-".to_string()
    } else {
        tags.join(" ")
    }
}

fn count_open_markdown_tasks(body: &str) -> usize {
    body.lines()
        .filter(|line| {
            let t = line.trim_start();
            t.starts_with("- [ ] ") || t.starts_with("* [ ] ")
        })
        .count()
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

            let note = store
                .get_note(note_id)
                .map_err(|e| (-32000, e.to_string()))?;
            // Wall 5 hard privacy: strictly require active Live status with zero bypass flags.
            if !note.is_live_now() {
                return Ok(tool_error(
                    "Note is marked Local (private). Only Live notes can be read over MCP.",
                ));
            }
            let proposals = store
                .list_proposals(&note.id, Some(ProposalStatus::Pending))
                .map_err(|e| (-32000, e.to_string()))?;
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
                Err(VaultError::NoteNotLive(_)) => {
                    return Ok(tool_error(
                        "Target note is marked Local (private). Only Live notes accept agent proposals.",
                    ));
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

            // Wall 5 hard privacy: verify target note is currently Live before exposing its proposals.
            let note = store
                .get_note(note_id)
                .map_err(|e| (-32000, e.to_string()))?;
            if !note.is_live_now() {
                return Ok(tool_error(
                    "Target note is marked Local (private). Only Live notes expose proposals over MCP.",
                ));
            }

            let proposals = store
                .list_proposals(note_id, status)
                .map_err(|e| (-32000, e.to_string()))?;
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

fn handle_resources_list(store: &VaultStore, params: &Value) -> Result<Value, (i64, String)> {
    let live_notes = store
        .list_notes(None, true)
        .map_err(|e| (-32000, e.to_string()))?;

    let offset = params
        .get("cursor")
        .and_then(Value::as_str)
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(0);

    let mut all_resources = Vec::with_capacity(live_notes.len() + 2);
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
        let note = store
            .get_note(note_id)
            .map_err(|e| (-32000, e.to_string()))?;
        if !note.is_live_now() {
            return Err((-32001, "Requested note is marked Local (private).".to_string()));
        }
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

fn fit_single_summary_in_list(
    summary: &engram_core::NoteSummary,
    make_envelope: &dyn Fn(Value) -> String,
) -> Value {
    let mut clone = summary.clone();
    let (capped_preview, _) = cap_string_to_json_budget(&clone.preview, 1024);
    clone.preview = capped_preview;
    let (capped_title, _) = cap_string_to_json_budget(&clone.title, 512);
    clone.title = capped_title;
    if let Some(ws) = clone.workspace.as_deref() {
        let (capped_ws, _) = cap_string_to_json_budget(ws, 256);
        clone.workspace = Some(capped_ws);
    }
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
    fallback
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
                let more_after_one = offset + 1 < total_count;
                let next_off = if more_after_one {
                    Some(offset + 1)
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

    let more_after = offset + packed.len() < total_count;
    let truncated = hit_cap || item_truncated || more_after;
    let next_offset = if more_after {
        Some(offset + packed.len())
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
    let mut lo = 0usize;
    let mut hi = note.body.len();
    let mut best_cut = 0usize;

    while lo <= hi {
        let mid = lo + (hi - lo) / 2;
        let cut = snap_utf8_floor(&note.body, mid);
        let mut clone = note.clone();
        clone.body = note.body[..cut].to_string();
        let mut val = serde_json::to_value(&clone).unwrap_or(Value::Null);
        if let Some(obj) = val.as_object_mut() {
            obj.insert("bodyTruncated".into(), json!(true));
            obj.insert("totalBodyBytes".into(), json!(note.body.len()));
        }
        let encoded = make_envelope(val);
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

    let mut clone = note.clone();
    clone.body = note.body[..best_cut].to_string();
    let mut val = serde_json::to_value(&clone).unwrap_or(Value::Null);
    if let Some(obj) = val.as_object_mut() {
        obj.insert("bodyTruncated".into(), json!(true));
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
        let more = hit_cap || has_more_in_db || packed.len() < total_page;
        let next_off = if more {
            Some(offset + packed.len())
        } else {
            None
        };
        let candidate = build(&packed, more || query_truncated, next_off);
        if candidate.len() > MAX_INLINE_BYTES {
            packed.pop();
            if packed.is_empty() {
                let more_after_one = has_more_in_db || 1 < total_page;
                let single_next = if more_after_one {
                    Some(offset + 1)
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

    let more = hit_cap || has_more_in_db || packed.len() < total_page;
    let next_offset = if more {
        Some(offset + packed.len())
    } else {
        None
    };
    build(&packed, more || query_truncated || item_truncated, next_offset)
}

fn pack_read_response(
    note: Note,
    proposals: Vec<Proposal>,
    offset: usize,
    max_bytes: Option<usize>,
) -> String {
    let total_body_bytes = note.body.len();
    let start = snap_utf8_ceil(&note.body, offset);
    let remaining = &note.body[start..];
    let slice_cap = match max_bytes {
        Some(b) => snap_utf8_floor(remaining, b),
        None => remaining.len(),
    };
    let candidate_body = &remaining[..slice_cap];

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
    let proposals_truncated = packed_proposals.len() < proposals_total;

    let build = |body_slice: &str, truncated: bool, next_offset: Option<usize>| -> String {
        let mut sliced_note = note.clone();
        sliced_note.body = body_slice.to_string();
        serialize_compact(&json!({
            "note": sliced_note,
            "pendingProposals": packed_proposals,
            "pendingProposalsTotal": proposals_total,
            "proposalsTruncated": proposals_truncated,
            "offset": start,
            "nextOffset": next_offset,
            "totalBodyBytes": total_body_bytes,
            "truncated": truncated
        }))
    };

    // Fast path: full candidate slice fits under MAX_INLINE_BYTES
    let full_end = start + candidate_body.len();
    let full_more = full_end < total_body_bytes;
    let full_encoded = build(
        candidate_body,
        full_more || proposals_truncated,
        if full_more { Some(full_end) } else { None },
    );
    if full_encoded.len() <= MAX_INLINE_BYTES {
        return full_encoded;
    }

    // Binary search largest valid UTF-8 prefix of candidate_body that fits within MAX_INLINE_BYTES
    let mut lo = 0usize;
    let mut hi = candidate_body.len();
    let mut best_cut = 0usize;
    while lo <= hi {
        let mid = lo + (hi - lo) / 2;
        let cut = snap_utf8_floor(candidate_body, mid);
        let next = start + cut;
        let more = next < total_body_bytes;
        let encoded = build(
            &candidate_body[..cut],
            more || proposals_truncated,
            if more { Some(next) } else { None },
        );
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

    let next = start + best_cut;
    let more = next < total_body_bytes;
    build(
        &candidate_body[..best_cut],
        more || proposals_truncated,
        if more { Some(next) } else { None },
    )
}

fn pack_propose_response(proposal: Proposal) -> String {
    let full = serialize_compact(&json!({
        "queued": true,
        "truncated": false,
        "proposal": proposal
    }));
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
        let encoded = serialize_compact(&json!({
            "queued": true,
            "truncated": true,
            "proposal": p
        }));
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
    serialize_compact(&json!({
        "queued": true,
        "truncated": true,
        "proposal": p
    }))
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
        assert_eq!(tools.len(), 5);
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
        assert!(r_pages >= 2, "102 resources must paginate across multiple <= 8,800 B pages");
        assert_eq!(total_resources, 102, "must visit engram://active + engram://ribbon + all 100 live notes");
    }

    #[test]
    fn test_engram_ribbon_resource_backward_compat_active_and_cli_propose() {
        let tmp = TempDir::new().unwrap();
        let store = VaultStore::open(tmp.path().to_path_buf()).unwrap();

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
        assert_eq!(skip_direct_priv["reason"], "note_is_local_private");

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
    }
}
