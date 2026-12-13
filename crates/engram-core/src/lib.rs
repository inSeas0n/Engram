pub mod frontmatter;
pub mod store;
pub mod types;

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
