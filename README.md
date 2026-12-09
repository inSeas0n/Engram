# Engram (`v1.0.0`)

[![DOI](https://zenodo.org/badge/DOI/10.5281/zenodo.25025932.svg)](https://doi.org/10.5281/zenodo.25025932) · **Version `v1.0.1` DOI:** [`10.5281/zenodo.25025933`](https://doi.org/10.5281/zenodo.25025933) *(Concept: [`10.5281/zenodo.25025932`](https://doi.org/10.5281/zenodo.25025932))*

A minimalist, local-first working-memory scratchpad & quiet margin whispers companion — built with **Tauri v2 (Rust + WebView2)**, **TipTap Live Markdown**, **SQLite WAL + FTS5**, and a native Rust **MCP stdio server**.

## Key Features

- **Slim Floating Rail (`368 × 640 px`)**: Frameless window with adaptive OS Light/Dark themes (`#FFFFFF` 5-tier surfaces / `#131314` dark), subtle 4-color live hairline crown, variable `Roboto Flex` + `Newsreader` + `Roboto Mono` reading comfort popover (`Aa`), Always-on-Top pin, Zen chrome fade, system tray presence, and global hotkey (`Alt+Shift+N`).
- **Seamless Live Markdown**: Headings, bold/italic, inline code, fenced code blocks, blockquotes, and clickable `- [ ]` checklists render cleanly as you type while saving pure `.md` + light YAML frontmatter to `~/.antigravity/notes/`.
- **Zero In-Window LLM**: Deterministic first-line titles, instant local SQLite FTS5 search (`Ctrl+K`), and 100% of AI reasoning delegated over MCP.
- **Privacy-First `● Live` Bridge (Wall-5 Fail-Closed Matrix)**: Only notes explicitly toggled **Live** (with optional ephemeral `live_until` expiry) are exposed over MCP (`engram_list_live`, `engram_search`, `engram_read`, `engram://ribbon`, `engram://active`). Private notes remain strictly invisible across all MCP tools and resources.
- **Non-Destructive Margin Whispers**: AI assistants contribute findings, links, or tasks via `engram_propose_block` (or CLI `propose`), appearing live in the margin to **Accept** or **Dismiss** — never overwriting your prose.

## Keyboard Shortcuts

| Shortcut | Action |
| :--- | :--- |
| `Alt+Shift+N` | Global toggle (summon / hide slim rail from anywhere) |
| `Ctrl+K` | Slim FTS5 note switcher (grouped by workspace + recency) |
| `Ctrl+N` | Create instant scratch note |
| `Ctrl+Shift+L` | Toggle `● Live` visibility to MCP clients |
| `Ctrl+Shift+P` | Toggle Always-on-Top pin |
| `Ctrl+\` | Toggle Zen chrome fade |

## Environment Variables

| Variable | Legacy Fallback | Purpose | Default |
| :--- | :--- | :--- | :--- |
| `ENGRAM_VAULT_DIR` | `ANTIGRAVITY_NOTES_DIR` | Override Markdown + SQLite FTS5 vault path | `~/.antigravity/notes` |

## Building & Verification

```powershell
# Run Rust unit & privacy-matrix tests across engram-core, engram-mcp, and src-tauri
cargo test --workspace

# Run frontend TypeScript check, Vite production build, and saveQueue tests
npm ci
npm run build
node --test tests/saveQueue.test.mjs

# Run standalone release desktop window directly (pass --hidden to start silently in system tray)
.\target\release\engram.exe
.\target\release\engram.exe --hidden

# Install standalone desktop app (%LOCALAPPDATA%\Programs\Engram) & MCP plugin
pwsh -NoLogo -NoProfile -NonInteractive -File .\scripts\install-app.ps1
cargo build --release -p engram-mcp
pwsh -NoLogo -NoProfile -NonInteractive -File .\scripts\install-plugin.ps1
```

## Author & AI Disclosure

**Jordan D. Endres** — Independent Researcher ([https://jordanendres.com](https://jordanendres.com), [jdendres93@gmail.com](mailto:jdendres93@gmail.com)).

*AI Assistance Disclosure:* This work made use of **Gemini 4 Neon xHigh** AI assistance for Rust/Tauri/TypeScript implementation drafting and test engineering. All architecture decisions, privacy invariants, builds, and test suites were independently verified by the author.

## License

MIT License — see [LICENSE](LICENSE).
