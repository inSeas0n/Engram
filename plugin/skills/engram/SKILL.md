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

- **Hard Live-Only Boundary (Wall 5)**: Every MCP tool and resource enforces `live: true` OR an unexpired `live_until` RFC3339 UTC timestamp (set via Shift-click or the `15m` button on the Engram header pill). Private `Local` notes, expired `live_until` notes, and missing/malformed frontmatter files fail closed with the uniform error `"Note not found or not Live."` (zero existence oracle) and cannot be read, searched, or proposed to over MCP — there are no `live_only` or `allow_private` bypass flags.
- **Keep User Prose Sacred & Whisper Hygiene**: Never silently overwrite user text. Every agent contribution goes through `engram_propose_block` (1–4 concise sentences or one checklist item, capped at 4,096 B, with a short `source` label such as `Antigravity · auth-refactor`). Whispers are deduplicated on normalized text while pending, suppressed for 7 days after user dismissal (`suppressed: true`), auto-expired after 14 days pending, and capped at 25 pending per note.
- **Bounded Inline Payloads**: Model-facing MCP tools and Markdown resources enforce an `8,800 B` UTF-8 inline cap (`engram_open_pane` stays `<= 4 KiB`, `engram_app_snapshot` stays `<= 256 KiB` with strict empty-domain CSP) with clean truncation metadata (`truncated`, `nextOffset`, or `?offset=<byte>` URI cursors).

## Breakthrough Queue & Callback Protocol

- **Stage & Priority Tags**: Open `- [ ]` checklist items in `● Live` notes support optional priority (`#p0`/`#p1`/`#p2` or `[P0]`..`[P2]`) and stage tags: `#needle` (strictly read-only falsification), `#implement` (build/optimize), and `#certify` (Lean 4/Z3/Arb/regression verification).
- **Queueing Discoveries**: Propose new follow-ups via `engram_propose_block(note_id, content="#needle [P1] <target> — kill if <condition>", kind="task", source="...")`; user Accept promotes them to `- [ ]` items.
- **Read-Only Verdict Linkage (`taskHash`)**: When launched from **Engram Live** (`Needle-Test ↗` / `Run in New Chat ↗`), report outcomes via `engram_propose_block(..., kind="insight", source="Antigravity · Needle:<hash>" | "Antigravity · Run:<hash>")` with content prefixed `[Needle:<hash>]` or `[Run:<hash>]`. The 8-char `taskHash` strips stage/priority tokens before hashing, preserving verdict links when a task is promoted from `#needle` to `#implement`.

## Tool Reference

| Tool / Resource | Purpose |
| :--- | :--- |
| `engram_list_live(workspace?, include_body?, offset?, limit?)` | List currently active **Live** notes (persistent `live: true` or unexpired `live_until`). |
| `engram_search(query, workspace?, limit?, offset?)` | Strict Live-only SQLite FTS5 search (`limit` `1..=50`, BM25 title > workspace > body, punctuated identifiers). |
| `engram_read(note_id, offset?, max_bytes?)` | Read a Live note's Markdown body, metadata, and pending whispers with UTF-8 byte cursor pagination. |
| `engram_propose_block(note_id, content, source?, kind?)` | Queue a non-destructive margin suggestion (`kind`: `insight`, `task`, `link`, `cleanup`, `title`) on a Live note. |
| `engram_list_proposals(note_id, status?, offset?, limit?)` | Check proposal status (`pending`, `accepted`, `dismissed`) for a Live note. |
| `engram_open_pane(note_id?, workspace?, query?)` | Open the read-only **Engram Live** MCP App (Whispers Inbox, Breakthrough Queue, Live Notes). |
| `engram://ribbon` / `engram://active` / `engram://note/<id>` | MCP Markdown resources exposing compact L0 Live headers and full Live notes (`<= 8,800 B` with `?offset=<byte>`). |
| `engram-mcp.exe --cli propose [--workspace <ws>] --kind <k> --author <a> --content "<text>"` | Headless Wall-5 whisper CLI: uses `--content` (never `--body`; embed `[ref:<tag>]` inline), returns uniform `"note_not_found_or_not_live"` on missing/private notes. |
| `engram-mcp.exe --cli status --ref-tags <csv>` | Strictly read-only Wall-5 status lookup distinguishing `pending`, `accepted`, `dismissed`, `expired`, and `evicted` whispers. |
| `engram-mcp.exe --cli list-live [--vault <dir>] [--workspace <ws>] [--include-body]` | Strictly read-only Wall-5 Live listing (`VaultStore::list_live_full_notes_readonly`, `"readonly": true`, `0` SQLite writes/dir creations, `<= 32 KiB`/note cap; `--cli status`/`doctor` also `open_readonly`, unknown flags exit `2`). Stage a `TemporaryDirectory` copy only as a legacy fallback when `--cli doctor` lacks `"readonly": true`. |

## Verification

- Confirm plugin validity with `agy plugin validate --strict "$env:USERPROFILE\.gemini\config\plugins\engram"`.
- Confirm live tool availability via `engram_list_live` and verify private or expired `live_until` notes are strictly excluded across all tools and resources.
