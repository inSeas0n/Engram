# Engram (`engram` v1.0.0)

Local-first working-memory scratchpad and quiet margin whispers companion for Antigravity — the working-memory counterpart to `hippo` (long-term retrieval) and `cortex` (live working-tree engine).

## Capabilities

- **Slim Floating Rail (`368 × 640 px`)**: Frameless Tauri v2 (Rust + WebView2) window with Google Material 3 Light/Dark surfaces (`Auto` / `Light` / `Dark`), Google 4-color live indicator hairline, `Roboto Flex` + `Newsreader` + `Roboto Mono` reading comfort popover (`Aa`), Always-on-Top pin, Zen chrome fade, system tray presence, and global hotkey (`Alt+Shift+N`).
- **Seamless Live Markdown**: Plain `.md` files with minimal YAML frontmatter stored in `~/.antigravity/notes/` (override via `ENGRAM_VAULT_DIR`, legacy fallback `ANTIGRAVITY_NOTES_DIR`) and indexed live in SQLite WAL + FTS5.
- **Privacy-First `● Live` Boundary**: Only notes toggled **Live** are visible to Antigravity by default. Private `Local` scratch notes stay hidden unless explicitly requested.
- **Non-Destructive Margin Whispers**: Agents submit insights, tasks, links, cleanups, or title proposals via `engram_propose_block`; suggestions appear as calm Accept / Dismiss margin cards without ever overwriting user prose.

## MCP Tools & Resources (`engram-mcp.exe`)

| Tool / Resource | Purpose |
| :--- | :--- |
| `engram_list_live` | List notes currently toggled **Live** (optional `workspace` filter and `include_body`). |
| `engram_search` | Instant SQLite FTS5 search (`live_only` defaults to `true`). |
| `engram_read` | Read full Markdown body, metadata, and pending whispers for one note. |
| `engram_propose_block` | Attach a non-destructive margin whisper (`insight`, `task`, `link`, `cleanup`, `title`). |
| `engram_list_proposals` | Inspect proposal status (`pending`, `accepted`, `dismissed`). |
| `engram://active` / `engram://note/<id>` | MCP Markdown resources exposing active Live notes directly. |

## Source & Build

Source lives in `C:\Antigravity\Engram`. Rebuild desktop app and plugin bundle with:

```powershell
cd C:\Antigravity\Engram
npm run build
cargo build --release -p engram-app --features custom-protocol
cargo build --release -p engram-mcp
pwsh -NoLogo -NoProfile -NonInteractive -File .\scripts\install-plugin.ps1
```
