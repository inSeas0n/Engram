include!("../engram-core/build_hash.rs");

fn main() {
    let manifest_dir =
        PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir
        .parent()
        .and_then(Path::parent)
        .expect("engram-mcp workspace root");

    emit_target_source_hash(
        repo_root,
        "ENGRAM_MCP_SOURCE_HASH",
        &[
            "Cargo.toml",
            "crates/engram-core/Cargo.toml",
            "crates/engram-core/build.rs",
            "crates/engram-core/build_hash.rs",
            "crates/engram-mcp/Cargo.toml",
            "crates/engram-mcp/build.rs",
            "crates/engram-mcp/assets/whispers.html",
            "vite.mcp-app.config.ts",
            "package.json",
        ],
        &[
            DirWalkSpec {
                rel_dir: "crates/engram-core/src",
                exts: &[".rs"],
                skip_dirs: &[],
            },
            DirWalkSpec {
                rel_dir: "crates/engram-mcp/src",
                exts: &[".rs"],
                skip_dirs: &[],
            },
            DirWalkSpec {
                rel_dir: "src/mcp-app",
                exts: &[".ts", ".tsx", ".css", ".html"],
                skip_dirs: &[],
            },
        ],
    );
}
