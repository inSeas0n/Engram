include!("../crates/engram-core/build_hash.rs");

fn main() {
    let manifest_dir =
        PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir.parent().expect("engram-app workspace root");

    emit_target_source_hash(
        repo_root,
        "ENGRAM_DESKTOP_SOURCE_HASH",
        &[
            "Cargo.toml",
            "crates/engram-core/Cargo.toml",
            "crates/engram-core/build.rs",
            "crates/engram-core/build_hash.rs",
            "src-tauri/Cargo.toml",
            "src-tauri/build.rs",
            "src-tauri/tauri.conf.json",
            "package.json",
            "index.html",
            "vite.config.ts",
        ],
        &[
            DirWalkSpec {
                rel_dir: "crates/engram-core/src",
                exts: &[".rs"],
                skip_dirs: &[],
            },
            DirWalkSpec {
                rel_dir: "src-tauri/src",
                exts: &[".rs"],
                skip_dirs: &[],
            },
            DirWalkSpec {
                rel_dir: "src",
                exts: &[".ts", ".tsx", ".css", ".html"],
                skip_dirs: &["mcp-app"],
            },
        ],
    );

    tauri_build::build()
}
