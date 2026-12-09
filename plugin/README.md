# Engram (`engram` v1.0.0)

Local-first working-memory scratchpad and quiet margin whispers companion for Antigravity — the working-memory counterpart to `hippo` (long-term retrieval) and `cortex` (live working-tree engine).

## Capabilities

- **Slim Floating Rail (`368 × 640 px`)**: Frameless Tauri v2 (Rust + WebView2) window with Google Material 3 Light/Dark surfaces (`Auto` / `Light` / `Dark`), Google 4-color live indicator hairline, `Roboto Flex` + `Newsreader` + `Roboto Mono` reading comfort popover (`Aa`), Always-on-Top pin, Zen chrome fade, system tray presence, and global hotkey (`Alt+Shift+N`).
- **Seamless Live Markdown**: Plain `.md` files with minimal YAML frontmatter stored in `~/.antigravity/notes/` (override via `ENGRAM_VAULT_DIR`, legacy fallback `ANTIGRAVITY_NOTES_DIR`) and indexed in SQLite WAL + FTS5 with stat-checked zero-write steady-state reads.
- **Hard Privacy-by-Construction `● Live` Boundary (Wall 5)**: Every MCP tool and resource strictly serves only notes toggled **Live** (`live: true`) or within an active ephemeral **15-minute Live** window (`live_until`, toggled via Shift-click or the `15m` header pill). Private `Local` notes and missing/malformed frontmatter fail closed with zero MCP bypass parameters.
- **Non-Destructive Margin Whispers**: Agents submit insights, tasks, links, cleanups, or title proposals via `engram_propose_block`; suggestions appear as calm Accept / Dismiss margin cards without ever overwriting user prose.

## MCP Tools & Resources (`engram-mcp.exe`)

| Tool / Resource | Purpose |
| :--- | :--- |
| `engram_list_live` | List notes currently active **Live** (optional `workspace`, `include_body`, `offset`, `limit`). |
| `engram_search` | Strict Live-only SQLite FTS5 search (`limit` `1..=50`, BM25 title > workspace > body, punctuated identifiers). |
| `engram_read` | Read a Live note's Markdown body, metadata, and pending whispers with UTF-8 `offset` pagination. |
| `engram_propose_block` | Attach a non-destructive margin whisper (`insight`, `task`, `link`, `cleanup`, `title`) to a Live note. |
| `engram_list_proposals` | Inspect proposal status (`pending`, `accepted`, `dismissed`) on a Live note. |
| `engram://active` / `engram://note/<id>` | MCP Markdown resources exposing active Live notes (`<= 8,800 B` cap with `?offset=<byte>` pagination). |

## Source & Build

Source lives at [https://github.com/inSeas0n/Engram](https://github.com/inSeas0n/Engram). From the repository root, rebuild the desktop app and plugin bundle with:

```powershell
npm run build
cargo build --release -p engram-app --features custom-protocol
pwsh -NoLogo -NoProfile -NonInteractive -File .\scripts\install-plugin.ps1
```
