---
name: engram
description: Read Live Markdown working-memory notes from the local Engram slim companion window, search Live notes via SQLite FTS5, and send quiet non-destructive margin whispers (insight, task, link, cleanup, title) that the user accepts or dismisses. Don't use for Google Docs (use gdocs) or Hippo multi-domain RAG archives (use hippo).
---
<!-- governance: audience=agent authority=normative lifecycle=current mutation=human-approved -->

# Engram Working-Memory Bridge

Engram stores plain Markdown scratchpad notes in `~/.antigravity/notes/` (configurable via `ENGRAM_VAULT_DIR`) and exposes the local MCP server `engram_engram` (native Rust binary `engram-mcp.exe`).

## Decision Tree

1. **Need active working-memory context?** Call `engram_list_live(include_body=false)` first (or read `engram://active` when only 1–2 short notes are Live), then call `engram_read(note_id, offset?)` on relevant notes.
2. **Looking for an older Live thought, workspace note, or code symbol (`session.ts:84`, `api_client.py`)?** Call `engram_search(query, workspace?, limit?, offset?)` (H1 title outranks workspace and body).
3. **Want to add an insight, file citation, checklist item, or cleaner title to a Live note?** Never edit `~/.antigravity/notes/*.md` directly — call `engram_propose_block(note_id, content, source?, kind?)` so it appears as a calm Accept/Dismiss margin whisper card.
4. **Checking whether the user accepted a suggestion?** Call `engram_list_proposals(note_id, status?, offset?, limit?)`.

## Privacy & Non-Destructive Invariants

- **Hard Live-Only Boundary (Wall 5)**: Every MCP tool and resource enforces `live: true` OR an unexpired `live_until` RFC3339 UTC timestamp (set via Shift-click or the `15m` button on the Engram header pill). Private `Local` notes, expired `live_until` notes, and missing/malformed frontmatter files fail closed and cannot be read, searched, or proposed to over MCP — there are no `live_only` or `allow_private` bypass flags.
- **Keep User Prose Sacred**: Never silently overwrite user text. Every agent contribution goes through `engram_propose_block` (1–4 concise sentences or one checklist item, capped at 4,096 B, deduplicated while pending, with a short `source` label such as `Antigravity · auth-refactor`).
- **Bounded Inline Payloads**: All 5 MCP tools and both resources enforce an `8,800 B` UTF-8 inline cap with clean truncation metadata (`truncated`, `nextOffset`, or `?offset=<byte>` URI cursors).

## Tool Reference

| Tool / Resource | Purpose |
| :--- | :--- |
| `engram_list_live(workspace?, include_body?, offset?, limit?)` | List currently active **Live** notes (persistent `live: true` or unexpired `live_until`). |
| `engram_search(query, workspace?, limit?, offset?)` | Strict Live-only SQLite FTS5 search (`limit` `1..=50`, BM25 title > workspace > body, punctuated identifiers). |
| `engram_read(note_id, offset?, max_bytes?)` | Read a Live note's Markdown body, metadata, and pending whispers with UTF-8 byte cursor pagination. |
| `engram_propose_block(note_id, content, source?, kind?)` | Queue a non-destructive margin suggestion (`kind`: `insight`, `task`, `link`, `cleanup`, `title`) on a Live note. |
| `engram_list_proposals(note_id, status?, offset?, limit?)` | Check proposal status (`pending`, `accepted`, `dismissed`) for a Live note. |
| `engram://active` / `engram://note/<id>` | MCP Markdown resources exposing active Live notes (supports `?offset=<byte>` pagination within `8,800 B`). |

## Verification

- Confirm plugin validity with `agy plugin validate --strict "$env:USERPROFILE\.gemini\config\plugins\engram"`.
- Confirm live tool availability via `engram_list_live` and verify private or expired `live_until` notes are strictly excluded across all tools and resources.
