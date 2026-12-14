include!("build_hash.rs");

fn main() {
    let manifest_dir =
        PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir
        .parent()
        .and_then(Path::parent)
        .expect("engram-core workspace root");

    emit_target_source_hash(
        repo_root,
        "ENGRAM_CORE_SOURCE_HASH",
        &[
            "Cargo.toml",
            "crates/engram-core/Cargo.toml",
            "crates/engram-core/build.rs",
            "crates/engram-core/build_hash.rs",
        ],
        &[DirWalkSpec {
            rel_dir: "crates/engram-core/src",
            exts: &[".rs"],
            skip_dirs: &[],
        }],
    );
}
