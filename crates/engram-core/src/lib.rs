pub mod frontmatter;
pub mod store;
pub mod types;

pub use frontmatter::{derive_preview, derive_title, parse_markdown, serialize_markdown};
pub use store::{default_vault_dir, VaultError, VaultResult, VaultStore, INDEX_DB_NAME, STAMP_FILE_NAME};
pub use types::{
    Note, NoteMeta, NoteSummary, Proposal, ProposalKind, ProposalStatus, UpdateNotePatch,
};
