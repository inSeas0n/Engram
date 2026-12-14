pub mod frontmatter;
pub mod store;
pub mod types;

/// Deterministic compile-time SHA-256 of `engram-core` (`Cargo.toml` + `src/**/*.rs`)
/// using the Connectome `rel\0raw_bytes\0` framing (matching Go `internal/buildinfo`).
pub const CORE_SOURCE_HASH: &str = env!("ENGRAM_CORE_SOURCE_HASH");

pub use frontmatter::{derive_preview, derive_title, parse_markdown, serialize_markdown};
pub use store::{
    default_vault_dir, normalize_proposal_content, sha256_hex, LiveVaultSnapshot, SyncStats,
    VaultError, VaultResult, VaultStore, INDEX_DB_NAME, MAX_PENDING_PROPOSALS_PER_NOTE,
    MAX_PROPOSAL_CONTENT_BYTES, PROPOSAL_DISMISS_COOLDOWN_DAYS, PROPOSAL_PENDING_TTL_DAYS,
    STAMP_FILE_NAME,
};
pub use types::{
    compute_live_until_rfc3339, parse_rfc3339_utc, Note, NoteMeta, NoteSummary, Proposal,
    ProposalKind, ProposalStatus, UpdateNotePatch,
};

#[cfg(test)]
mod build_hash_tests {
    use super::CORE_SOURCE_HASH;

    #[test]
    fn engram_core_source_hash_is_valid_sha256_hex() {
        assert_eq!(CORE_SOURCE_HASH.len(), 64);
        assert!(
            CORE_SOURCE_HASH
                .bytes()
                .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')),
            "expected lowercase hex sha256, got {CORE_SOURCE_HASH}"
        );
    }
}
