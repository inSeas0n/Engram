# Engram (v1.0.0)

A minimalist, local-first working-memory scratchpad & quiet margin whispers companion for **Antigravity** — aligned with **Hippo**, **Cortex**, and **PyKit** — built with **Tauri v2 (Rust + WebView2)**, **TipTap Live Markdown**, **SQLite WAL + FTS5**, and a native Rust **MCP stdio server**.

## Key Features

- **Slim Floating Rail (`368 × 640 px`)**: Frameless window with adaptive OS Light/Dark themes (`#FFFFFF` 5-tier surfaces / `#131314` dark), subtle Google 4-color live hairline crown, variable `Roboto Flex` + `Newsreader` + `Roboto Mono` reading comfort popover (`Aa`), Always-on-Top pin, Zen chrome fade, system tray presence, and global hotkey (`Alt+Shift+N`).
- **Seamless Live Markdown**: Headings, bold/italic, inline code, fenced code blocks, blockquotes, and clickable `- [ ]` checklists render cleanly as you type while saving pure `.md` + light YAML frontmatter to `~/.antigravity/notes/`.
- **Zero In-Window LLM**: Deterministic first-line titles, instant local SQLite FTS5 search (`Ctrl+K`), and 100% of AI reasoning delegated to Antigravity over MCP.
- **Privacy-First `● Live` Bridge**: Only notes toggled **Live** are exposed to Antigravity (`engram_list_live`, `engram_search`, `engram_read`, `engram://active`).
- **Non-Destructive Margin Whispers**: Antigravity contributes findings or tasks via `engram_propose_block`, appearing live in the margin to **Accept** or **Dismiss** — never overwriting your prose.

## Keyboard Shortcuts

| Shortcut | Action |
| :--- | :--- |
| `Alt+Shift+N` | Global toggle (summon / hide slim rail from anywhere) |
| `Ctrl+K` | Slim FTS5 note switcher (grouped by workspace + recency) |
| `Ctrl+N` | Create instant scratch note |
| `Ctrl+Shift+L` | Toggle `● Live` visibility to Antigravity |
| `Ctrl+Shift+P` | Toggle Always-on-Top pin |
| `Ctrl+\` | Toggle Zen chrome fade |

## Environment Variables

| Variable | Legacy Fallback | Purpose | Default |
| :--- | :--- | :--- | :--- |
| `ENGRAM_VAULT_DIR` | `ANTIGRAVITY_NOTES_DIR` | Override Markdown + SQLite FTS5 vault path | `~/.antigravity/notes` |

## Running & Development

```powershell
# Run standalone release desktop window directly (pass --hidden to start silently in system tray)
.\target\release\engram.exe
.\target\release\engram.exe --hidden

# Rebuild, install standalone desktop app (%LOCALAPPDATA%\Programs\Engram),
# register Start Menu + App Paths (Win+R -> engram), and configure Windows startup (--hidden)
pwsh -NoLogo -NoProfile -NonInteractive -File .\scripts\install-app.ps1

# Rebuild MCP server and install plugin (~/.gemini/config/plugins/engram)
cargo build --release -p engram-mcp
pwsh -NoLogo -NoProfile -NonInteractive -File .\scripts\install-plugin.ps1
```
