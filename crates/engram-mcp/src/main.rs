use engram_core::{ProposalKind, ProposalStatus, VaultStore};
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};
use std::path::PathBuf;

const DEFAULT_PROTOCOL_VERSION: &str = "2025-03-26";
const SERVER_NAME: &str = "engram";
const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() {
    let vault_dir = parse_vault_dir_arg();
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

fn parse_vault_dir_arg() -> Option<PathBuf> {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if let Some(val) = arg.strip_prefix("--vault=") {
            if !val.trim().is_empty() {
                return Some(PathBuf::from(val.trim()));
            }
        } else if arg == "--vault" {
            if let Some(val) = args.next() {
                if !val.trim().is_empty() {
                    return Some(PathBuf::from(val.trim()));
                }
            }
        }
    }
    None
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
        "resources/list" => handle_resources_list(store),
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
        "instructions": "Engram working-memory scratchpad bridge. Read notes marked Live with engram_list_live / engram_read / engram_search, and submit non-destructive margin whispers via engram_propose_block without overwriting user prose."
    })
}

fn handle_tools_list() -> Value {
    json!({
        "tools": [
            {
                "name": "engram_list_live",
                "description": "List notes currently toggled Live in Engram (optionally filtered by workspace). Respects privacy: local-only scratch notes are excluded.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "workspace": {
                            "type": "string",
                            "description": "Optional workspace tag to filter notes by."
                        },
                        "include_body": {
                            "type": "boolean",
                            "description": "When true, include full Markdown body for each live note (defaults to false for compact listing)."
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
                "description": "Instant SQLite FTS5 search across Engram notes. Defaults to Live notes only; pass live_only=false only when the user explicitly asks to search private/local scratch notes too.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "query": {
                            "type": "string",
                            "description": "Search keywords."
                        },
                        "workspace": {
                            "type": "string",
                            "description": "Optional workspace tag filter."
                        },
                        "live_only": {
                            "type": "boolean",
                            "description": "Restrict to Live notes (default: true)."
                        },
                        "limit": {
                            "type": "integer",
                            "minimum": 1,
                            "maximum": 50,
                            "description": "Max results to return (default: 10)."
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
                "description": "Read a specific Engram note's full Markdown body, metadata, and pending margin proposals by note ID.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "note_id": {
                            "type": "string",
                            "description": "Note ID returned by engram_list_live or engram_search."
                        },
                        "allow_private": {
                            "type": "boolean",
                            "description": "Set true only if the user explicitly asked to read a Local (non-Live) note."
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
                "description": "Attach a non-destructive margin suggestion (Whisper) to an Engram note. Appears live in the Engram window for the user to Accept or Dismiss; never silently overwrites user prose.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "note_id": {
                            "type": "string",
                            "description": "Target note ID."
                        },
                        "content": {
                            "type": "string",
                            "description": "Concise Markdown text or checklist item to propose."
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
                "description": "List margin proposals attached to an Engram note (pending, accepted, or dismissed).",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "note_id": {
                            "type": "string",
                            "description": "Target note ID."
                        },
                        "status": {
                            "type": "string",
                            "enum": ["pending", "accepted", "dismissed"],
                            "description": "Optional status filter."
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

    let output = match name {
        "engram_list_live" => {
            let workspace = args.get("workspace").and_then(Value::as_str);
            let include_body = args
                .get("include_body")
                .and_then(Value::as_bool)
                .unwrap_or(false);

            if include_body {
                let notes = store
                    .list_live_full_notes(workspace)
                    .map_err(|e| (-32000, e.to_string()))?;
                json!({
                    "count": notes.len(),
                    "notes": notes
                })
            } else {
                let summaries = store
                    .list_notes(workspace, true)
                    .map_err(|e| (-32000, e.to_string()))?;
                json!({
                    "count": summaries.len(),
                    "notes": summaries
                })
            }
        }
        "engram_search" => {
            let query = args
                .get("query")
                .and_then(Value::as_str)
                .ok_or((-32602, "Missing required argument: query".to_string()))?;
            let workspace = args.get("workspace").and_then(Value::as_str);
            let live_only = args
                .get("live_only")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let limit = args
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(10) as usize;

            let results = store
                .search_notes(query, workspace, live_only, limit)
                .map_err(|e| (-32000, e.to_string()))?;
            json!({
                "query": query,
                "liveOnly": live_only,
                "count": results.len(),
                "results": results
            })
        }
        "engram_read" => {
            let note_id = args
                .get("note_id")
                .and_then(Value::as_str)
                .ok_or((-32602, "Missing required argument: note_id".to_string()))?;
            let allow_private = args
                .get("allow_private")
                .and_then(Value::as_bool)
                .unwrap_or(false);

            let note = store
                .get_note(note_id)
                .map_err(|e| (-32000, e.to_string()))?;
            if !note.live && !allow_private {
                return Ok(tool_error(
                    "Note is marked Local (private). Ask the user to toggle Live on or pass allow_private=true if explicitly requested.",
                ));
            }
            let proposals = store
                .list_proposals(&note.id, Some(ProposalStatus::Pending))
                .map_err(|e| (-32000, e.to_string()))?;
            json!({
                "note": note,
                "pendingProposals": proposals
            })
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
            let kind = args
                .get("kind")
                .and_then(Value::as_str)
                .map(ProposalKind::parse)
                .unwrap_or(ProposalKind::Insight);

            let note = store
                .get_note(note_id)
                .map_err(|e| (-32000, e.to_string()))?;
            if !note.live {
                return Ok(tool_error(
                    "Target note is marked Local (private). Only Live notes accept agent proposals.",
                ));
            }

            let proposal = store
                .add_proposal(note_id, source, kind, content)
                .map_err(|e| (-32000, e.to_string()))?;
            json!({
                "queued": true,
                "proposal": proposal
            })
        }
        "engram_list_proposals" => {
            let note_id = args
                .get("note_id")
                .and_then(Value::as_str)
                .ok_or((-32602, "Missing required argument: note_id".to_string()))?;
            let status = args
                .get("status")
                .and_then(Value::as_str)
                .map(ProposalStatus::parse);
            let proposals = store
                .list_proposals(note_id, status)
                .map_err(|e| (-32000, e.to_string()))?;
            json!({
                "noteId": note_id,
                "count": proposals.len(),
                "proposals": proposals
            })
        }
        other => return Err((-32602, format!("Unknown tool: {other}"))),
    };

    let text = serde_json::to_string(&output).unwrap_or_else(|_| "{}".to_string());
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
    json!({
        "content": [
            {
                "type": "text",
                "text": msg
            }
        ],
        "isError": true
    })
}

fn handle_resources_list(store: &VaultStore) -> Result<Value, (i64, String)> {
    let live_notes = store
        .list_notes(None, true)
        .map_err(|e| (-32000, e.to_string()))?;

    let mut resources = vec![json!({
        "uri": "engram://active",
        "name": "Active Live Notes",
        "description": "Combined Markdown view of all notes currently toggled Live in Engram.",
        "mimeType": "text/markdown"
    })];

    for note in live_notes {
        let ws = note
            .workspace
            .as_deref()
            .map(|w| format!(" [{w}]"))
            .unwrap_or_default();
        resources.push(json!({
            "uri": format!("engram://note/{}", note.id),
            "name": format!("{}{}", note.title, ws),
            "description": note.preview,
            "mimeType": "text/markdown"
        }));
    }

    Ok(json!({ "resources": resources }))
}

fn handle_resources_read(store: &VaultStore, params: &Value) -> Result<Value, (i64, String)> {
    let uri = params
        .get("uri")
        .and_then(Value::as_str)
        .ok_or((-32602, "Missing resource uri".to_string()))?;

    if uri == "engram://active" {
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
        return Ok(json!({
            "contents": [{
                "uri": uri,
                "mimeType": "text/markdown",
                "text": md
            }]
        }));
    }

    if let Some(note_id) = uri.strip_prefix("engram://note/") {
        let note = store
            .get_note(note_id)
            .map_err(|e| (-32000, e.to_string()))?;
        if !note.live {
            return Err((-32001, "Requested note is marked Local (private).".to_string()));
        }
        return Ok(json!({
            "contents": [{
                "uri": uri,
                "mimeType": "text/markdown",
                "text": note.body
            }]
        }));
    }

    Err((-32602, format!("Unknown resource URI: {uri}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn mcp_lifecycle_tools_and_resources() {
        let dir = TempDir::new().unwrap();
        let store = VaultStore::open(dir.path()).unwrap();
        let live_note = store
            .create_note(
                Some("# API v2 Notes\n\nKeep JSON framing simple.".into()),
                Some("demo-ws".into()),
                true,
            )
            .unwrap();
        let private_note = store
            .create_note(
                Some("# Secret Diary\n\nPrivate thoughts.".into()),
                None,
                false,
            )
            .unwrap();

        let init = handle_request(
            &store,
            &json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}),
        )
        .unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], "engram");

        let active = handle_request(
            &store,
            &json!({"jsonrpc":"2.0","id":2,"method":"resources/read","params":{"uri":"engram://active"}}),
        )
        .unwrap();
        let text = active["result"]["contents"][0]["text"].as_str().unwrap();
        assert!(text.contains("API v2 Notes"));
        assert!(!text.contains("Secret Diary"));

        let priv_resp = handle_request(
            &store,
            &json!({
                "jsonrpc":"2.0","id":3,"method":"tools/call",
                "params":{"name":"engram_read","arguments":{"note_id": private_note.id}}
            }),
        )
        .unwrap();
        assert_eq!(priv_resp["result"]["isError"], true);

        let prop_resp = handle_request(
            &store,
            &json!({
                "jsonrpc":"2.0","id":4,"method":"tools/call",
                "params":{
                    "name":"engram_propose_block",
                    "arguments":{
                        "note_id": live_note.id,
                        "source":"Antigravity · test",
                        "kind":"task",
                        "content":"Add Connect framing regression test"
                    }
                }
            }),
        )
        .unwrap();
        assert_eq!(prop_resp["result"]["isError"], false);
        let pending = store
            .list_proposals(&live_note.id, Some(ProposalStatus::Pending))
            .unwrap();
        assert_eq!(pending.len(), 1);
    }
}
