<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/hero-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="assets/hero-light.svg">
    <img alt="Engram (v1.0.1): Local-first working-memory Markdown rail and privacy-gated MCP companion" src="assets/hero-light.svg" width="100%">
  </picture>
</p>

<p align="center">
  <a href="https://github.com/inSeas0n/Engram/releases/tag/v1.0.1"><img src="https://img.shields.io/github/v/release/inSeas0n/Engram?style=flat-square&color=3085ff&label=Release" alt="Release v1.0.1"></a>
  <a href="https://doi.org/10.5281/zenodo.25025933"><img src="https://img.shields.io/badge/v1.0.1_DOI-10.5281%2Fzenodo.25025933-3085ff?style=flat-square" alt="v1.0.1 DOI"></a>
  <a href="https://github.com/inSeas0n/Engram/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/inSeas0n/Engram/ci.yml?branch=main&style=flat-square&label=CI" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-01ad57?style=flat-square" alt="License: MIT"></a>
  <a href="https://jordanendres.com/systems#tools"><img src="https://img.shields.io/badge/Showcase-jordanendres.com-7472fe?style=flat-square" alt="Tools Showcase"></a>
</p>

<!-- fleet:constellation:start -->
> **[@inSeas0n Research Constellation](https://github.com/inSeas0n)** · [Pillar III · Formal & Tools](https://jordanendres.com/systems#math-abstract) · Related: [`MathAbstract`](https://github.com/inSeas0n/MathAbstract) · [`dred-egglog`](https://github.com/inSeas0n/dred-egglog) · [Agent Index](llms.txt) · [All 16 Repos](https://github.com/inSeas0n/inSeas0n/blob/main/docs/CATALOG.md)
<!-- fleet:constellation:end -->

# Engram (`v1.0.1`)

**Engram** is a minimalist, local-first working-memory Markdown scratchpad (`368 × 640 px` floating rail) built with **Tauri v2 (Rust + WebView2)**, **TipTap Live Markdown**, **SQLite WAL + FTS5**, and a native Rust **MCP stdio server**. Notes persist as pure `.md` files with zero in-window LLM; only notes explicitly toggled **● Live** are visible over MCP, where agents contribute non-destructive margin whispers you accept or dismiss.

### Key Capabilities (`v1.0.1`)

| Layer | Design & Guarantee | Hotkey / Interface |
| :--- | :--- | :--- |
| **Slim Floating Rail** | `368 × 640 px` frameless Light/Dark rail, Always-on-Top pin, Zen chrome fade, system tray | `Alt+Shift+N` · `Ctrl+Shift+P` · `Ctrl+\` |
| **Pure Live Markdown** | TipTap live rendering backed by atomic `.md` + YAML frontmatter in `~/.antigravity/notes/` | `Ctrl+N` · `ENGRAM_VAULT_DIR` |
| **Local SQLite WAL + FTS5** | Instant deterministic search with zero-write steady-state MCP reads | `Ctrl+K` note switcher |
| **Wall-5 Fail-Closed Privacy** | Strict `● Live` / `live_until` gate across every MCP tool & resource; private notes invisible | `Ctrl+Shift+L` · `engram_list_live` / `search` / `read` |
| **Quiet Margin Whispers** | Non-destructive CAS proposals (`insight`, `task`, `link`, `cleanup`, `title`) you Accept/Dismiss | `engram_propose_block` · `engram_open_pane` |

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/privacy-arch-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="assets/privacy-arch-light.svg">
    <img alt="Engram Local-First Vault, Wall-5 Fail-Closed Privacy Gate, Rust MCP Stdio Server, and Quiet Margin Whispers Architecture" src="assets/privacy-arch-light.svg" width="100%">
  </picture>
</p>

## 60-Second Quickstart & Verification

```powershell
# 1. Run Rust unit & Wall-5 privacy-matrix tests across engram-core, engram-mcp, and src-tauri
cargo test --workspace --offline

# 2. Typecheck frontend, run Vite production build, and verify saveQueue serialization
npm ci && npx tsc --noEmit && npm run build && node --test tests/saveQueue.test.mjs

# 3. Install standalone desktop app & native Rust MCP plugin (Windows)
pwsh -NoLogo -NoProfile -NonInteractive -File .\scripts\install-app.ps1
cargo build --release -p engram-mcp && pwsh -NoLogo -NoProfile -NonInteractive -File .\scripts\install-plugin.ps1
```

## Deep-Dive Documentation

- **Features, Shortcuts & Setup:** [`docs/USAGE.md`](docs/USAGE.md) — Full feature breakdown, 6-shortcut reference table, `ENGRAM_VAULT_DIR` override, and desktop/plugin installation commands.
- **Engineering & Wall-5 Privacy Invariants:** [`AGENTS.md`](AGENTS.md) — Authoritative privacy-by-construction, SQLite WAL, atomic-write, MCP cap, and build-swap rules.
- **Agent & Archival Metadata:** [`llms.txt`](llms.txt) · [`CITATION.cff`](CITATION.cff) · [Tools Showcase](https://jordanendres.com/systems#tools) · Concept DOI [`10.5281/zenodo.25025932`](https://doi.org/10.5281/zenodo.25025932).

<details>
<summary>BibTeX Citation (Engram v1.0.1)</summary>

```bibtex
@software{endres2026engram,
  author       = {Jordan D. Endres},
  title        = {Engram: Local-First Working-Memory Scratchpad and Privacy-Gated MCP Companion},
  year         = {2026},
  month        = dec,
  version      = {1.0.1},
  publisher    = {Zenodo},
  doi          = {10.5281/zenodo.25025933},
  url          = {https://doi.org/10.5281/zenodo.25025933}
}
```

</details>

## Licensing & Attribution

- **License:** **MIT License** — see [`LICENSE`](LICENSE).
- **Author:** Jordan D. Endres — Independent Researcher ([jordanendres.com](https://jordanendres.com) · [ORCID `0009-0007-1081-324X`](https://orcid.org/0009-0007-1081-324X) · [jdendres93@gmail.com](mailto:jdendres93@gmail.com)).

*AI Assistance Disclosure:* Architecture scaffolding, Rust/Tauri/TypeScript implementation, and test suites are developed with AI assistance (Gemini 4 Neon xHigh); all privacy invariants, builds, and verification suites are independently machine-verified and human-reviewed.

*Affiliation Disclaimer:* This work is independent research by Jordan D. Endres and is not affiliated with, endorsed by, sponsored by, or officially connected to Google LLC, Google DeepMind, or Alphabet Inc. Any references to Gemini or Google products denote third-party tools used or evaluated; all trademarks belong to their respective owners.
