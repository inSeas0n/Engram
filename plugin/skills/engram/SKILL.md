---
name: engram
description: Read Live Markdown working-memory notes from the local Engram slim companion window, search the SQLite FTS5 vault, and send quiet non-destructive margin whispers (insight, task, link, cleanup, title) that the user accepts or dismisses. Don't use for Google Docs (use gdocs) or Hippo multi-domain RAG archives (use hippo).
---
<!-- governance: audience=agent authority=normative lifecycle=current mutation=human-approved -->

# Engram Working-Memory Bridge

Engram stores plain Markdown scratchpad notes in `~/.antigravity/notes/` (configurable via `ENGRAM_VAULT_DIR`) and exposes the local MCP server `engram_engram` (native Rust binary `engram-mcp.exe`).

## Decision Tree

1. **Need active working-memory context?** Call `engram_list_live(include_body=false)` first (or read `engram://active` when only 1–2 short notes are Live), then call `engram_read(note_id)` on relevant notes.
2. **Looking for an older thought or workspace note?** Call `engram_search(query, workspace?)` (keeps `live_only=true` by default).
3. **Want to add an insight, file citation, checklist item, or cleaner title to a note?** Never edit `~/.antigravity/notes/*.md` directly — call `engram_propose_block(note_id, content, source, kind)` so it appears as a calm Accept/Dismiss margin whisper card.
4. **Checking whether the user accepted a suggestion?** Call `engram_list_proposals(note_id, status?)`.

## Privacy & Non-Destructive Invariants

- **Respect the `● Live` Boundary**: Only notes toggled **Live** are active context. Never pass `live_only=false` or `allow_private=true` unless the user explicitly asks to inspect private/local scratch notes.
- **Keep User Prose Sacred**: Never silently overwrite user text. Every agent contribution goes through `engram_propose_block` (1–4 concise sentences or one checklist item, with a short `source` label such as `Antigravity · auth-refactor`).

## Tool Reference

| Tool / Resource | Purpose |
| :--- | :--- |
| `engram_list_live(workspace?, include_body?)` | List notes currently toggled **Live** (optionally filtered by workspace tag). |
| `engram_search(query, workspace?, live_only?, limit?)` | Instant local SQLite FTS5 search (`live_only` defaults to `true`). |
| `engram_read(note_id, allow_private?)` | Read full Markdown body, metadata, and pending margin whispers for one note. |
| `engram_propose_block(note_id, content, source?, kind?)` | Queue a non-destructive margin suggestion (`kind`: `insight`, `task`, `link`, `cleanup`, `title`). |
| `engram_list_proposals(note_id, status?)` | Check proposal status (`pending`, `accepted`, `dismissed`). |
| `engram://active` / `engram://note/<id>` | MCP Markdown resources exposing active Live notes directly. |

## Verification

- Confirm plugin validity with `agy plugin validate --strict "$env:USERPROFILE\.gemini\config\plugins\engram"`.
- Confirm live tool availability via `engram_list_live` and verify private notes (`live: false`) are excluded by default.
