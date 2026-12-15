use crate::frontmatter::{
    derive_preview, derive_title, normalize_line_endings, parse_frontmatter_header, parse_markdown,
    serialize_markdown, split_closed_frontmatter_prefix, split_frontmatter,
};
use crate::types::{
    parse_rfc3339_utc, Note, NoteMeta, NoteSummary, Proposal, ProposalKind, ProposalStatus,
    UpdateNotePatch,
};
use chrono::Utc;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, UNIX_EPOCH};
use thiserror::Error;
use uuid::Uuid;

pub const STAMP_FILE_NAME: &str = ".proposals.stamp";
pub const INDEX_DB_NAME: &str = ".index.db";
pub const MAX_PROPOSAL_CONTENT_BYTES: usize = 4096;
pub const MAX_PROPOSAL_SOURCE_BYTES: usize = 160;
pub const PROPOSAL_DISMISS_COOLDOWN_DAYS: i64 = 7;
pub const PROPOSAL_PENDING_TTL_DAYS: i64 = 14;
pub const MAX_PENDING_PROPOSALS_PER_NOTE: usize = 25;
const FRONTMATTER_PEEK_INITIAL_BYTES: usize = 1024;
const FRONTMATTER_PEEK_MAX_BYTES: usize = 8192;

pub fn is_valid_note_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

static TMP_NONCE: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SyncStats {
    pub files_scanned: usize,
    pub files_read: usize,
    pub upserted: usize,
    pub deleted: usize,
    pub write_tx_count: usize,
}

#[derive(Debug, Error)]
pub enum VaultError {
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
    #[error("SQLite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("Note not found: {0}")]
    NoteNotFound(String),
    #[error("Note is not Live (private): {0}")]
    NoteNotLive(String),
    #[error("Proposal not found: {0}")]
    ProposalNotFound(String),
    #[error("Invalid note identifier: {0}")]
    InvalidId(String),
    #[error("Invalid proposal: {0}")]
    InvalidProposal(String),
    #[error("Invalid timestamp: {0}")]
    InvalidTimestamp(String),
}

pub type VaultResult<T> = Result<T, VaultError>;

/// Compute lowercase hex SHA-256 digest of a byte slice.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}

/// Normalize proposal text (trim, collapse whitespace runs to single spaces, lowercase)
/// so trivially reformatted duplicates and dismissed whispers match reliably.
pub fn normalize_proposal_content(raw: &str) -> String {
    raw.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Strictly read-only, Wall-5-safe receipt for a requested `[ref:<tag>]` across Live notes.
/// Never contains note titles, bodies, note IDs, or Private-note existence hints.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RefTagReceipt {
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proposal_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
}

/// Result of a single-connection, single-sync snapshot of all currently Live notes,
/// their proposals, optional explicit note lookup, and optional FTS5/LIKE search hits.
#[derive(Debug, Clone)]
pub struct LiveVaultSnapshot {
    pub live_notes: Vec<(Note, String)>,
    pub proposals_by_note: HashMap<String, Vec<Proposal>>,
    pub search_hits: Option<Vec<NoteSummary>>,
    pub explicit_note: Option<Note>,
}

/// Canonical vault directory (`~/.antigravity/notes`), preserving all existing notes seamlessly.
/// Overrideable via `ENGRAM_VAULT_DIR` (or legacy fallback `ANTIGRAVITY_NOTES_DIR`).
pub fn default_vault_dir() -> PathBuf {
    for var in ["ENGRAM_VAULT_DIR", "ANTIGRAVITY_NOTES_DIR"] {
        if let Ok(custom) = std::env::var(var) {
            let trimmed = custom.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed);
            }
        }
    }
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
    home.join(".antigravity").join("notes")
}

#[derive(Debug, Clone)]
pub struct VaultStore {
    root: PathBuf,
}

struct PendingUpsert {
    meta: NoteMeta,
    title: String,
    preview: String,
    body: String,
    file_path: String,
    mtime_ns: i64,
    size: i64,
    content_sha256: String,
}

enum TxNoteState {
    Fresh(Note),
    MissingNoWrite,
    MissingCleaned,
    NotLiveNoWrite,
    NotLiveCleaned,
    InvalidIdNoWrite(String),
    InvalidIdCleaned(String),
}

impl VaultStore {
    pub fn open(root: impl AsRef<Path>) -> VaultResult<Self> {
        let root_path = root.as_ref().to_path_buf();
        fs::create_dir_all(&root_path)?;
        let store = Self { root: root_path };
        store.init_db()?;
        store.sync_from_disk()?;
        Ok(store)
    }

    pub fn open_default() -> VaultResult<Self> {
        Self::open(default_vault_dir())
    }

    /// Construct a strictly read-only VaultStore handle without creating directories,
    /// migrating schema, or performing any disk-to-SQLite sync writes.
    pub fn open_readonly(root: impl AsRef<Path>) -> Self {
        Self {
            root: root.as_ref().to_path_buf(),
        }
    }

    /// Construct a strictly read-only VaultStore handle for the default vault directory.
    pub fn open_default_readonly() -> Self {
        Self::open_readonly(default_vault_dir())
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn db_path(&self) -> PathBuf {
        self.root.join(INDEX_DB_NAME)
    }

    fn stamp_path(&self) -> PathBuf {
        self.root.join(STAMP_FILE_NAME)
    }

    pub fn note_path(&self, id: &str) -> VaultResult<PathBuf> {
        if !is_valid_note_id(id) {
            return Err(VaultError::InvalidId(id.to_string()));
        }
        Ok(self.root.join(format!("{id}.md")))
    }

    fn connect(&self) -> VaultResult<Connection> {
        let conn = Connection::open(self.db_path())?;
        // Always register busy_timeout BEFORE WAL / synchronous pragmas.
        conn.busy_timeout(Duration::from_millis(5000))?;
        let mode: String = conn.pragma_query_value(None, "journal_mode", |r| r.get(0))?;
        if !mode.eq_ignore_ascii_case("wal") {
            conn.pragma_update(None, "journal_mode", "WAL")?;
        }
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        Ok(conn)
    }

    fn connect_readonly(&self) -> VaultResult<Option<Connection>> {
        let path = self.db_path();
        if !path.is_file() {
            return Ok(None);
        }
        let conn = Connection::open_with_flags(
            &path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        conn.busy_timeout(Duration::from_millis(5000))?;
        conn.pragma_update(None, "query_only", "ON")?;
        Ok(Some(conn))
    }

    fn init_db(&self) -> VaultResult<()> {
        let mut conn = self.connect()?;

        // Steady-state fast path: read-only schema check performs 0 write locks / 0 write tx.
        if schema_is_current(&conn)? {
            return Ok(());
        }

        // Serialize schema creation and migrations inside an IMMEDIATE transaction
        // so concurrent openers never race on `duplicate column name` or table rebuilds.
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS notes (
                id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                preview TEXT NOT NULL,
                body TEXT NOT NULL,
                live INTEGER NOT NULL DEFAULT 0,
                live_until TEXT,
                live_until_us INTEGER,
                workspace TEXT,
                pinned INTEGER NOT NULL DEFAULT 0,
                created TEXT NOT NULL,
                updated TEXT NOT NULL,
                file_path TEXT NOT NULL,
                file_mtime_ns INTEGER,
                file_size INTEGER,
                content_sha256 TEXT
            );

            CREATE VIRTUAL TABLE IF NOT EXISTS notes_fts USING fts5(
                id UNINDEXED,
                title,
                body,
                workspace,
                tokenize = 'unicode61'
            );

            CREATE TABLE IF NOT EXISTS proposals (
                id TEXT PRIMARY KEY,
                note_id TEXT NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
                source TEXT NOT NULL,
                kind TEXT NOT NULL DEFAULT 'insight',
                content TEXT NOT NULL,
                content_sha256 TEXT,
                status TEXT NOT NULL DEFAULT 'pending',
                created TEXT NOT NULL,
                dismissed_at TEXT,
                updated_at TEXT
            );
            ",
        )?;

        // Idempotent ALTER TABLE migrations re-checked strictly inside the IMMEDIATE transaction.
        let note_cols = table_columns(&tx, "notes")?;
        for (col, ty) in [
            ("live_until", "TEXT"),
            ("live_until_us", "INTEGER"),
            ("file_mtime_ns", "INTEGER"),
            ("file_size", "INTEGER"),
            ("content_sha256", "TEXT"),
        ] {
            if !note_cols.contains(col) {
                tx.execute(&format!("ALTER TABLE notes ADD COLUMN {col} {ty}"), [])?;
            }
        }

        let prop_cols = table_columns(&tx, "proposals")?;
        if !prop_cols.contains("content_sha256") {
            tx.execute("ALTER TABLE proposals ADD COLUMN content_sha256 TEXT", [])?;
        }
        if !prop_cols.contains("dismissed_at") {
            tx.execute("ALTER TABLE proposals ADD COLUMN dismissed_at TEXT", [])?;
        }
        if !prop_cols.contains("updated_at") {
            tx.execute("ALTER TABLE proposals ADD COLUMN updated_at TEXT", [])?;
        }

        // Upgrade pre-existing databases whose `proposals` table lacks `ON DELETE CASCADE`,
        // purging any pre-existing orphaned proposals so the FK constraint is always satisfied.
        if !proposals_has_cascade_fk(&tx)? {
            tx.execute_batch(
                "
                DROP TABLE IF EXISTS proposals_v2;
                CREATE TABLE proposals_v2 (
                    id TEXT PRIMARY KEY,
                    note_id TEXT NOT NULL REFERENCES notes(id) ON DELETE CASCADE,
                    source TEXT NOT NULL,
                    kind TEXT NOT NULL DEFAULT 'insight',
                    content TEXT NOT NULL,
                    content_sha256 TEXT,
                    status TEXT NOT NULL DEFAULT 'pending',
                    created TEXT NOT NULL,
                    dismissed_at TEXT,
                    updated_at TEXT
                );
                INSERT INTO proposals_v2 (
                    id, note_id, source, kind, content, content_sha256, status, created, dismissed_at, updated_at
                )
                SELECT p.id, p.note_id, p.source, p.kind, p.content, p.content_sha256, p.status, p.created, p.dismissed_at, p.updated_at
                FROM proposals p
                WHERE EXISTS (SELECT 1 FROM notes n WHERE n.id = p.note_id);
                DROP TABLE proposals;
                ALTER TABLE proposals_v2 RENAME TO proposals;
                ",
            )?;
        }

        tx.execute_batch(
            "
            CREATE INDEX IF NOT EXISTS idx_proposals_note_status
                ON proposals(note_id, status, created DESC);
            CREATE INDEX IF NOT EXISTS idx_proposals_dedup
                ON proposals(note_id, status, kind, content_sha256);
            ",
        )?;

        tx.commit()?;
        Ok(())
    }

    /// Seed one starter note + sample margin whisper only if the vault is completely empty.
    pub fn ensure_welcome_seed(&self) -> VaultResult<Option<Note>> {
        let existing = self.list_notes(None, false)?;
        if !existing.is_empty() {
            return Ok(None);
        }

        let body = "# Welcome to Engram\n\nJot half-formed ideas, constraints, or repro steps here while you work. Flip **Live** on in the top bar and Antigravity can read this note directly over MCP — zero copy-paste.\n\n- [ ] Toggle **Live** off for private local scratch\n- [ ] Press **Ctrl+K** to switch or search notes instantly\n- [ ] Press **Alt+Shift+N** from anywhere to summon or tuck this window\n";
        let note = self.create_note(Some(body.to_string()), Some("getting-started".into()), true)?;
        let _ = self.add_proposal(
            &note.id,
            "Antigravity · Engram Bridge",
            ProposalKind::Insight,
            "Agent suggestions appear right here in the margin — click Accept to fold them into your note, or Dismiss to keep your words untouched.",
        )?;
        Ok(Some(self.get_note(&note.id)?))
    }

    /// Re-scan `.md` files on disk via stat-check first; performs 0 file reads and 0 SQLite write tx when unchanged.
    pub fn sync_from_disk(&self) -> VaultResult<()> {
        let _ = self.sync_from_disk_stats()?;
        Ok(())
    }

    /// Re-scan `.md` files on disk and return telemetry counters (reads, upserts, deletes, write transactions).
    pub fn sync_from_disk_stats(&self) -> VaultResult<SyncStats> {
        let mut conn = self.connect()?;
        self.sync_from_disk_on_conn(&mut conn)
    }

    fn sync_from_disk_on_conn(&self, conn: &mut Connection) -> VaultResult<SyncStats> {
        self.sync_from_disk_on_conn_with_hook(conn, || {})
    }

    fn sync_from_disk_on_conn_with_hook<F>(
        &self,
        conn: &mut Connection,
        on_before_commit_tx: F,
    ) -> VaultResult<SyncStats>
    where
        F: FnOnce(),
    {
        let mut stats = SyncStats::default();

        // 1. Read existing indexed file stats (pure read, no write transaction).
        //    Query `content_sha256 IS NOT NULL` instead of materializing a 64-byte SHA-256
        //    String per row in steady state; exact pre-tx SHAs are fetched only for changed IDs.
        let mut db_rows: HashMap<String, (Option<i64>, Option<i64>, bool, bool)> = {
            let mut stmt = conn.prepare_cached(
                "SELECT id, file_mtime_ns, file_size, content_sha256 IS NOT NULL FROM notes",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    (
                        r.get::<_, Option<i64>>(1)?,
                        r.get::<_, Option<i64>>(2)?,
                        r.get::<_, bool>(3)?,
                        false,
                    ),
                ))
            })?;
            let mut map = HashMap::new();
            for row in rows {
                let (id, meta) = row?;
                map.insert(id, meta);
            }
            map
        };

        // 2. Stat-scan *.md files on disk without reading file contents yet.
        //    Filter filename stems before touching metadata, and reuse `DirEntry::metadata()`
        //    (0 extra Win32 syscalls on non-symlink NTFS entries) with zero PathBuf/String allocs
        //    on steady-state matches.
        let mut to_read: Vec<(String, PathBuf, i64, i64, fs::Metadata)> = Vec::new();
        for entry in fs::read_dir(&self.root)? {
            let entry = entry?;
            let file_name = entry.file_name();
            let Some(name_str) = file_name.to_str() else {
                continue;
            };
            let Some(stem) = name_str.strip_suffix(".md") else {
                continue;
            };
            // Reject hidden, invalid, or traversal stems cleanly without poisoning SQLite.
            if !is_valid_note_id(stem) {
                continue;
            }
            let Some(file_meta) = resolve_entry_file_meta(&entry) else {
                continue;
            };
            stats.files_scanned += 1;
            let (mtime_ns, size) = file_stat(&file_meta);
            if let Some((db_mtime, db_size, has_sha, seen)) = db_rows.get_mut(stem) {
                *seen = true;
                if *has_sha && *db_mtime == Some(mtime_ns) && *db_size == Some(size) {
                    // Stat matches exactly: zero PathBuf alloc, zero String alloc, zero file read.
                    continue;
                }
            }
            to_read.push((stem.to_string(), entry.path(), mtime_ns, size, file_meta));
        }

        // 3. Identify deleted rows (indexed IDs no longer present on disk).
        let mut to_delete: Vec<String> = db_rows
            .iter()
            .filter(|&(_, (_, _, _, seen))| !*seen)
            .map(|(id, _)| id.clone())
            .collect();

        // Steady-state fast path: 0 file reads, 0 write transactions!
        if to_read.is_empty() && to_delete.is_empty() {
            return Ok(stats);
        }

        // Fetch exact pre-tx `content_sha256` strictly for changed/to_read IDs that already
        // exist in `db_rows`, preserving exact concurrency detection in Step 5.
        let mut orig_sha_by_id: HashMap<String, Option<String>> = HashMap::new();
        if !to_read.is_empty() {
            let mut sha_stmt =
                conn.prepare_cached("SELECT content_sha256 FROM notes WHERE id = ?1")?;
            for (stem, _, _, _, _) in &to_read {
                if db_rows.contains_key(stem) {
                    let sha: Option<String> = sha_stmt
                        .query_row(params![stem], |r| r.get(0))
                        .optional()?
                        .flatten();
                    orig_sha_by_id.insert(stem.clone(), sha);
                }
            }
        }

        // 4. Read only changed/new files and validate `meta.id == stem` via `is_valid_note_id()`.
        let mut to_upsert: Vec<PendingUpsert> = Vec::new();
        for (stem, path, mtime_ns, size, file_meta) in to_read {
            let raw = match fs::read_to_string(&path) {
                Ok(s) => s,
                Err(_) => continue,
            };
            stats.files_read += 1;
            let content_sha256 = sha256_hex(raw.as_bytes());
            let fallback_ts = metadata_modified_iso(&file_meta);
            let (meta, body) = parse_markdown(&raw, &stem, &fallback_ts);

            // Enforce strict filename-stem == frontmatter id and safe path validation.
            if meta.id != stem || !is_valid_note_id(&meta.id) {
                if db_rows.contains_key(&stem) {
                    to_delete.push(stem);
                }
                continue;
            }

            let title = derive_title(&body);
            let preview = derive_preview(&body);
            let file_path = path.to_string_lossy().to_string();

            to_upsert.push(PendingUpsert {
                meta,
                title,
                preview,
                body,
                file_path,
                mtime_ns,
                size,
                content_sha256,
            });
        }

        if to_upsert.is_empty() && to_delete.is_empty() {
            return Ok(stats);
        }

        on_before_commit_tx();

        // 5. Commit all index mutations in one IMMEDIATE transaction, re-verifying against
        //    concurrent writers so stale pre-tx reads never resurrect deleted notes, clobber
        //    concurrent `update_note(live=false)`, or wipe proposals of concurrently created notes.
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        stats.write_tx_count = 1;

        for item in &to_upsert {
            let item_path = Path::new(&item.file_path);
            let disk_now = fs::metadata(item_path)
                .ok()
                .filter(|m| m.is_file())
                .map(|m| file_stat(&m));
            let orig_db = db_rows.get(&item.meta.id).map(|&(m, s, _, _)| {
                let sha = orig_sha_by_id.get(&item.meta.id).cloned().flatten();
                (m, s, sha)
            });
            let cur_db: Option<(Option<i64>, Option<i64>, Option<String>)> = tx
                .query_row(
                    "SELECT file_mtime_ns, file_size, content_sha256 FROM notes WHERE id = ?1",
                    params![&item.meta.id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;

            let raced = cur_db != orig_db || disk_now != Some((item.mtime_ns, item.size));
            if raced {
                match self.refresh_note_in_tx(&tx, &item.meta.id, item_path)? {
                    TxNoteState::Fresh(_) => stats.upserted += 1,
                    TxNoteState::MissingCleaned
                    | TxNoteState::NotLiveCleaned
                    | TxNoteState::InvalidIdCleaned(_) => {
                        stats.deleted += 1;
                    }
                    TxNoteState::NotLiveNoWrite
                    | TxNoteState::InvalidIdNoWrite(_)
                    | TxNoteState::MissingNoWrite => {}
                }
            } else {
                upsert_note_in_tx(
                    &tx,
                    &item.meta,
                    &item.title,
                    &item.preview,
                    &item.body,
                    &item.file_path,
                    Some(item.mtime_ns),
                    Some(item.size),
                    Some(&item.content_sha256),
                )?;
                stats.upserted += 1;
            }
        }

        for id in &to_delete {
            if let Ok(path) = self.note_path(id) {
                match fs::metadata(&path) {
                    Ok(file_meta) if file_meta.is_file() => {
                        // File exists inside the IMMEDIATE tx (e.g. concurrently recreated or invalid-id);
                        // reconcile via `refresh_note_in_tx` instead of blindly wiping proposals.
                        match self.refresh_note_in_tx(&tx, id, &path)? {
                            TxNoteState::Fresh(_) => stats.upserted += 1,
                            TxNoteState::MissingCleaned
                            | TxNoteState::NotLiveCleaned
                            | TxNoteState::InvalidIdCleaned(_) => {
                                stats.deleted += 1;
                            }
                            TxNoteState::NotLiveNoWrite
                            | TxNoteState::InvalidIdNoWrite(_)
                            | TxNoteState::MissingNoWrite => {}
                        }
                    }
                    _ => {
                        if has_stale_note_rows(&tx, id)? {
                            delete_note_rows_in_tx(&tx, id)?;
                            stats.deleted += 1;
                        }
                    }
                }
            } else if has_stale_note_rows(&tx, id)? {
                delete_note_rows_in_tx(&tx, id)?;
                stats.deleted += 1;
            }
        }

        tx.commit()?;
        Ok(stats)
    }

    pub fn create_note(
        &self,
        body: Option<String>,
        workspace: Option<String>,
        live: bool,
    ) -> VaultResult<Note> {
        self.create_note_with_hook(body, workspace, live, |_, _| {})
    }

    pub fn create_note_with_hook<F>(
        &self,
        body: Option<String>,
        workspace: Option<String>,
        live: bool,
        on_before_write: F,
    ) -> VaultResult<Note>
    where
        F: FnOnce(&str, &str),
    {
        let now = Utc::now().to_rfc3339();
        let id = Uuid::now_v7().to_string();
        let clean_workspace = workspace
            .map(|w| w.trim().to_string())
            .filter(|w| !w.is_empty());
        let meta = NoteMeta {
            id: id.clone(),
            live,
            live_until: None,
            workspace: clean_workspace,
            pinned: false,
            created: now.clone(),
            updated: now,
        };
        let body_text = body.unwrap_or_default();
        self.write_and_index(&meta, &body_text, on_before_write)?;
        self.get_note(&id)
    }

    pub fn get_note(&self, id: &str) -> VaultResult<Note> {
        let path = self.note_path(id)?;
        let expected_file_name = format!("{id}.md");

        match fs::metadata(&path) {
            Ok(file_meta) if file_meta.is_file() => {
                // Enforce exact case-sensitive on-disk filename match BEFORE touching SQLite
                // or reading disk (closes NTFS case-insensitive private-note oracles and
                // prevents phantom duplicate rows for omitted-id Live notes).
                if !path_matches_exact_filename(&path, &expected_file_name) {
                    return Err(VaultError::NoteNotFound(id.to_string()));
                }

                let mut conn = self.connect()?;
                let (mtime_ns, size) = file_stat(&file_meta);
                let existing = query_note_with_stat(&conn, id)?;
                if let Some((note, Some(db_mtime), Some(db_size), Some(_))) = existing {
                    if db_mtime == mtime_ns && db_size == size {
                        // Stat matches: 0 file reads, 0 SQLite write transactions!
                        return Ok(note);
                    }
                }

                // File is new or changed on disk: refresh strictly inside one IMMEDIATE tx so
                // concurrent `update_note` / `delete_note` can never be clobbered by a stale read.
                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                match self.refresh_note_in_tx(&tx, id, &path)? {
                    TxNoteState::Fresh(note) => {
                        tx.commit()?;
                        Ok(note)
                    }
                    TxNoteState::NotLiveNoWrite => Err(VaultError::NoteNotLive(id.to_string())),
                    TxNoteState::NotLiveCleaned => {
                        tx.commit()?;
                        Err(VaultError::NoteNotLive(id.to_string()))
                    }
                    TxNoteState::InvalidIdCleaned(bad) => {
                        tx.commit()?;
                        Err(VaultError::InvalidId(bad))
                    }
                    TxNoteState::InvalidIdNoWrite(bad) => Err(VaultError::InvalidId(bad)),
                    TxNoteState::MissingCleaned => {
                        tx.commit()?;
                        Err(VaultError::NoteNotFound(id.to_string()))
                    }
                    TxNoteState::MissingNoWrite => Err(VaultError::NoteNotFound(id.to_string())),
                }
            }
            Ok(_) | Err(_) => {
                // Re-verify missing-file status inside an IMMEDIATE tx before deleting proposals
                // so a concurrent `create_note` can never have its rows/proposals wiped.
                let mut conn = self.connect()?;
                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                match self.refresh_note_in_tx(&tx, id, &path)? {
                    TxNoteState::Fresh(note) => {
                        tx.commit()?;
                        Ok(note)
                    }
                    TxNoteState::NotLiveNoWrite => Err(VaultError::NoteNotLive(id.to_string())),
                    TxNoteState::NotLiveCleaned => {
                        tx.commit()?;
                        Err(VaultError::NoteNotLive(id.to_string()))
                    }
                    TxNoteState::InvalidIdCleaned(bad) => {
                        tx.commit()?;
                        Err(VaultError::InvalidId(bad))
                    }
                    TxNoteState::InvalidIdNoWrite(bad) => Err(VaultError::InvalidId(bad)),
                    TxNoteState::MissingCleaned => {
                        tx.commit()?;
                        Err(VaultError::NoteNotFound(id.to_string()))
                    }
                    TxNoteState::MissingNoWrite => Err(VaultError::NoteNotFound(id.to_string())),
                }
            }
        }
    }

    pub fn update_note(&self, id: &str, patch: UpdateNotePatch) -> VaultResult<Note> {
        self.update_note_with_hook(id, patch, |_, _| {})
    }

    pub fn update_note_with_hook<F>(
        &self,
        id: &str,
        patch: UpdateNotePatch,
        on_before_write: F,
    ) -> VaultResult<Note>
    where
        F: FnOnce(&str, &str),
    {
        let path = self.note_path(id)?;
        let validated_live_until: Option<Option<String>> = match patch.live_until {
            Some(Some(raw)) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    Some(None)
                } else if parse_rfc3339_utc(trimmed).is_some() {
                    Some(Some(trimmed.to_string()))
                } else {
                    return Err(VaultError::InvalidTimestamp(raw));
                }
            }
            Some(None) => Some(None),
            None => None,
        };

        let expected_file_name = format!("{id}.md");
        if let Ok(file_meta) = fs::metadata(&path) {
            if file_meta.is_file() && !path_matches_exact_filename(&path, &expected_file_name) {
                return Err(VaultError::NoteNotFound(id.to_string()));
            }
        }

        // Serialize read-modify-write inside an IMMEDIATE transaction so concurrent
        // proposal acceptance or metadata updates never clobber prose or frontmatter.
        let mut conn = self.connect()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

        let current = match self.refresh_note_in_tx(&tx, id, &path)? {
            TxNoteState::Fresh(note) => note,
            TxNoteState::MissingNoWrite => {
                return Err(VaultError::NoteNotFound(id.to_string()));
            }
            TxNoteState::MissingCleaned => {
                tx.commit()?;
                return Err(VaultError::NoteNotFound(id.to_string()));
            }
            TxNoteState::NotLiveNoWrite => {
                return Err(VaultError::NoteNotLive(id.to_string()));
            }
            TxNoteState::NotLiveCleaned => {
                tx.commit()?;
                return Err(VaultError::NoteNotLive(id.to_string()));
            }
            TxNoteState::InvalidIdNoWrite(bad_id) => {
                return Err(VaultError::InvalidId(bad_id));
            }
            TxNoteState::InvalidIdCleaned(bad_id) => {
                tx.commit()?;
                return Err(VaultError::InvalidId(bad_id));
            }
        };

        let now = Utc::now().to_rfc3339();
        let next_workspace = match patch.workspace {
            Some(opt) => opt.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
            None => current.workspace,
        };
        let next_live_until = match validated_live_until {
            Some(v) => v,
            None => current.live_until,
        };
        let next_meta = NoteMeta {
            id: current.id.clone(),
            live: patch.live.unwrap_or(current.live),
            live_until: next_live_until,
            workspace: next_workspace,
            pinned: patch.pinned.unwrap_or(current.pinned),
            created: current.created,
            updated: now,
        };
        let next_body = patch.body.unwrap_or(current.body);

        let content = serialize_markdown(&next_meta, &next_body);
        let content_sha256 = sha256_hex(content.as_bytes());
        on_before_write(&next_meta.id, &content_sha256);

        self.write_file_atomic(&next_meta.id, &path, content.as_bytes())?;
        let (mtime_ns, size) = fs::metadata(&path)
            .map(|m| file_stat(&m))
            .unwrap_or((0, content.len() as i64));

        let title = derive_title(&next_body);
        let preview = derive_preview(&next_body);
        let file_path = path.to_string_lossy().to_string();
        upsert_note_in_tx(
            &tx,
            &next_meta,
            &title,
            &preview,
            &next_body,
            &file_path,
            Some(mtime_ns),
            Some(size),
            Some(&content_sha256),
        )?;
        let pending_proposals: usize = tx.query_row(
            "SELECT COUNT(*) FROM proposals WHERE note_id = ?1 AND status = 'pending'",
            params![&next_meta.id],
            |r| r.get::<_, i64>(0),
        )? as usize;

        tx.commit()?;
        Ok(Note {
            id: next_meta.id,
            title,
            body: next_body,
            live: next_meta.live,
            live_until: next_meta.live_until,
            workspace: next_meta.workspace,
            pinned: next_meta.pinned,
            created: next_meta.created,
            updated: next_meta.updated,
            file_path,
            pending_proposals,
        })
    }

    pub fn delete_note(&self, id: &str) -> VaultResult<()> {
        let path = self.note_path(id)?;
        let expected_file_name = format!("{id}.md");
        let mut conn = self.connect()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if path.is_file() && path_matches_exact_filename(&path, &expected_file_name) {
            fs::remove_file(&path)?;
        }
        delete_note_rows_in_tx(&tx, id)?;
        tx.commit()?;
        Ok(())
    }

    pub fn list_notes(
        &self,
        workspace: Option<&str>,
        live_only: bool,
    ) -> VaultResult<Vec<NoteSummary>> {
        let mut conn = self.connect()?;
        self.sync_from_disk_on_conn(&mut conn)?;
        list_notes_on_conn(&conn, workspace, live_only)
    }

    /// Return full Note structs for all currently Live notes in ONE connection and 0 write tx when unchanged.
    pub fn list_live_full_notes(&self, workspace: Option<&str>) -> VaultResult<Vec<Note>> {
        let mut conn = self.connect()?;
        self.sync_from_disk_on_conn(&mut conn)?;
        let ws_filter = workspace.map(str::trim).filter(|s| !s.is_empty());
        let now = Utc::now();
        let now_us = now.timestamp_micros();

        let sql = "
            SELECT n.id, n.title, n.body, n.live, n.live_until, n.workspace, n.pinned,
                   n.created, n.updated, n.file_path,
                   (SELECT COUNT(*) FROM proposals p WHERE p.note_id = n.id AND p.status = 'pending')
            FROM notes n
            WHERE (n.live = 1 OR (n.live_until_us IS NOT NULL AND n.live_until_us > ?1))
              AND (?2 IS NULL OR lower(COALESCE(n.workspace, '')) = lower(?2))
            ORDER BY n.pinned DESC, n.updated DESC
        ";
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt.query_map(params![now_us, ws_filter], |r| {
            Ok(Note {
                id: r.get(0)?,
                title: r.get(1)?,
                body: r.get(2)?,
                live: r.get::<_, i64>(3)? != 0,
                live_until: r.get(4)?,
                workspace: r.get(5)?,
                pinned: r.get::<_, i64>(6)? != 0,
                created: r.get(7)?,
                updated: r.get(8)?,
                file_path: r.get(9)?,
                pending_proposals: r.get::<_, i64>(10)? as usize,
            })
        })?;

        let mut results = Vec::new();
        for row in rows {
            let note = row?;
            if note.is_live_at(now) {
                results.push(note);
            }
        }
        Ok(results)
    }

    /// Strictly read-only, zero-write listing of currently Live notes directly from `.md` files.
    /// Performs 0 directory creation, 0 SQLite opens, and 0 WAL/SHM mutations while enforcing
    /// identical Wall-5 filename-stem, frontmatter-id, and `Note::is_live_at(now)` invariants.
    pub fn list_live_full_notes_readonly(&self, workspace: Option<&str>) -> VaultResult<Vec<Note>> {
        if !self.root.is_dir() {
            return Ok(Vec::new());
        }
        let ws_filter = workspace.map(str::trim).filter(|s| !s.is_empty());
        let now = Utc::now();
        let mut results: Vec<Note> = Vec::new();

        let mut peek_buf = [0u8; FRONTMATTER_PEEK_MAX_BYTES];

        for entry in fs::read_dir(&self.root)? {
            let entry = entry?;
            let file_name = entry.file_name();
            let Some(name_str) = file_name.to_str() else {
                continue;
            };
            let Some(stem) = name_str.strip_suffix(".md") else {
                continue;
            };
            if !is_valid_note_id(stem) {
                continue;
            }
            let Some(file_meta) = resolve_entry_file_meta(&entry) else {
                continue;
            };
            let path = entry.path();
            let Ok(mut file) = File::open(&path) else {
                continue;
            };

            let (peek, peek_len) = peek_frontmatter_from_file(&mut file, stem, &mut peek_buf);
            let (meta, body) = match peek {
                FrontmatterPeek::NotLiveOrInvalid => continue,
                FrontmatterPeek::HeaderOnly(peek_meta) => {
                    if !readonly_meta_matches(&peek_meta, stem, now, ws_filter) {
                        continue;
                    }
                    let Some(raw) =
                        finish_reading_utf8_file(&mut file, &peek_buf[..peek_len], file_meta.len())
                    else {
                        continue;
                    };
                    let fallback_ts = metadata_modified_iso(&file_meta);
                    let (meta, body) = parse_markdown(&raw, stem, &fallback_ts);
                    if !readonly_meta_matches(&meta, stem, now, ws_filter) {
                        continue;
                    }
                    (meta, body)
                }
                FrontmatterPeek::CompleteFile(raw) => {
                    let without_bom = raw.trim_start_matches('\u{FEFF}');
                    let normalized = normalize_line_endings(without_bom);
                    let Some((header, body_raw)) = split_frontmatter(normalized.as_ref()) else {
                        continue;
                    };
                    let mut meta = parse_frontmatter_header(header, stem, "");
                    if !readonly_meta_matches(&meta, stem, now, ws_filter) {
                        continue;
                    }
                    if meta.created.is_empty() || meta.updated.is_empty() {
                        let fallback_ts = metadata_modified_iso(&file_meta);
                        if meta.created.is_empty() {
                            meta.created = fallback_ts.clone();
                        }
                        if meta.updated.is_empty() {
                            meta.updated = fallback_ts;
                        }
                    }
                    let body = body_raw.trim_start_matches('\n').to_string();
                    (meta, body)
                }
                FrontmatterPeek::NeedsFullRead => {
                    let Some(raw) =
                        finish_reading_utf8_file(&mut file, &peek_buf[..peek_len], file_meta.len())
                    else {
                        continue;
                    };
                    let fallback_ts = metadata_modified_iso(&file_meta);
                    let (meta, body) = parse_markdown(&raw, stem, &fallback_ts);
                    if !readonly_meta_matches(&meta, stem, now, ws_filter) {
                        continue;
                    }
                    (meta, body)
                }
            };

            let title = derive_title(&body);
            let file_path = path.to_string_lossy().to_string();
            let note = Note {
                id: meta.id,
                title,
                body,
                live: meta.live,
                live_until: meta.live_until,
                workspace: meta.workspace,
                pinned: meta.pinned,
                created: meta.created,
                updated: meta.updated,
                file_path,
                pending_proposals: 0,
            };
            if note.is_live_at(now) {
                results.push(note);
            }
        }

        results.sort_by(|a, b| {
            b.pinned
                .cmp(&a.pinned)
                .then_with(|| b.updated.cmp(&a.updated))
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(results)
    }

    /// Return a single active Live note and its proposals from ONE SQLite connection and ONE
    /// transaction snapshot, eliminating any 2-connection Wall-5 Live->Local TOCTOU window.
    pub fn get_live_note_with_proposals(
        &self,
        id: &str,
        status_filter: Option<ProposalStatus>,
    ) -> VaultResult<(Note, Vec<Proposal>)> {
        let path = self.note_path(id)?;
        let expected_file_name = format!("{id}.md");
        let mut conn = self.connect()?;

        match fs::metadata(&path) {
            Ok(file_meta) if file_meta.is_file() => {
                if !path_matches_exact_filename(&path, &expected_file_name) {
                    return Err(VaultError::NoteNotFound(id.to_string()));
                }
                let (mtime_ns, size) = file_stat(&file_meta);
                let now = Utc::now();

                // Fast steady-state path: single DEFERRED read transaction (0 write locks).
                {
                    let tx = conn.transaction_with_behavior(TransactionBehavior::Deferred)?;
                    let existing = query_note_with_stat(&tx, id)?;
                    if let Some((note, Some(db_mtime), Some(db_size), Some(_))) = existing {
                        if db_mtime == mtime_ns && db_size == size {
                            if !note.is_live_at(now) {
                                return Err(VaultError::NoteNotLive(id.to_string()));
                            }
                            let proposals = list_proposals_on_conn(&tx, &note.id, status_filter)?;
                            return Ok((note, proposals));
                        }
                    }
                }

                // Disk file is new or modified: refresh and read proposals in one IMMEDIATE tx.
                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                match self.refresh_note_in_tx(&tx, id, &path)? {
                    TxNoteState::Fresh(note) => {
                        if !note.is_live_at(now) {
                            tx.commit()?;
                            return Err(VaultError::NoteNotLive(id.to_string()));
                        }
                        let proposals = list_proposals_on_conn(&tx, &note.id, status_filter)?;
                        tx.commit()?;
                        Ok((note, proposals))
                    }
                    TxNoteState::NotLiveNoWrite => Err(VaultError::NoteNotLive(id.to_string())),
                    TxNoteState::NotLiveCleaned => {
                        tx.commit()?;
                        Err(VaultError::NoteNotLive(id.to_string()))
                    }
                    TxNoteState::InvalidIdCleaned(bad) => {
                        tx.commit()?;
                        Err(VaultError::InvalidId(bad))
                    }
                    TxNoteState::InvalidIdNoWrite(bad) => Err(VaultError::InvalidId(bad)),
                    TxNoteState::MissingCleaned => {
                        tx.commit()?;
                        Err(VaultError::NoteNotFound(id.to_string()))
                    }
                    TxNoteState::MissingNoWrite => Err(VaultError::NoteNotFound(id.to_string())),
                }
            }
            Ok(_) | Err(_) => {
                let now = Utc::now();
                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                match self.refresh_note_in_tx(&tx, id, &path)? {
                    TxNoteState::Fresh(note) => {
                        if !note.is_live_at(now) {
                            tx.commit()?;
                            return Err(VaultError::NoteNotLive(id.to_string()));
                        }
                        let proposals = list_proposals_on_conn(&tx, &note.id, status_filter)?;
                        tx.commit()?;
                        Ok((note, proposals))
                    }
                    TxNoteState::NotLiveNoWrite => Err(VaultError::NoteNotLive(id.to_string())),
                    TxNoteState::NotLiveCleaned => {
                        tx.commit()?;
                        Err(VaultError::NoteNotLive(id.to_string()))
                    }
                    TxNoteState::InvalidIdCleaned(bad) => {
                        tx.commit()?;
                        Err(VaultError::InvalidId(bad))
                    }
                    TxNoteState::InvalidIdNoWrite(bad) => Err(VaultError::InvalidId(bad)),
                    TxNoteState::MissingCleaned => {
                        tx.commit()?;
                        Err(VaultError::NoteNotFound(id.to_string()))
                    }
                    TxNoteState::MissingNoWrite => Err(VaultError::NoteNotFound(id.to_string())),
                }
            }
        }
    }

    /// Load all currently Live notes (with preview), joined proposals across Live notes,
    /// optional explicit Live note check, and optional FTS5/LIKE search hits in ONE SQLite
    /// connection, ONE stat-only disk sync, and ONE read transaction snapshot (zero N+1 opens).
    pub fn load_live_snapshot(
        &self,
        req_note_id: Option<&str>,
        workspace: Option<&str>,
        query: Option<&str>,
        max_hits: usize,
    ) -> VaultResult<LiveVaultSnapshot> {
        let mut conn = self.connect()?;
        self.sync_from_disk_on_conn(&mut conn)?;

        let tx = conn.transaction_with_behavior(TransactionBehavior::Deferred)?;
        let now = Utc::now();
        let now_us = now.timestamp_micros();

        let mut live_notes: Vec<(Note, String)> = Vec::new();
        let mut live_id_set: HashSet<String> = HashSet::new();
        {
            let mut stmt = tx.prepare(
                "
                SELECT n.id, n.title, n.body, n.live, n.live_until, n.workspace, n.pinned,
                       n.created, n.updated, n.file_path,
                       (SELECT COUNT(*) FROM proposals p WHERE p.note_id = n.id AND p.status = 'pending'),
                       n.preview
                FROM notes n
                WHERE (n.live = 1 OR (n.live_until_us IS NOT NULL AND n.live_until_us > ?1))
                ORDER BY n.pinned DESC, n.updated DESC
                ",
            )?;
            let rows = stmt.query_map(params![now_us], |r| {
                Ok((
                    Note {
                        id: r.get(0)?,
                        title: r.get(1)?,
                        body: r.get(2)?,
                        live: r.get::<_, i64>(3)? != 0,
                        live_until: r.get(4)?,
                        workspace: r.get(5)?,
                        pinned: r.get::<_, i64>(6)? != 0,
                        created: r.get(7)?,
                        updated: r.get(8)?,
                        file_path: r.get(9)?,
                        pending_proposals: r.get::<_, i64>(10)? as usize,
                    },
                    r.get::<_, String>(11)?,
                ))
            })?;
            for row in rows {
                let (note, preview) = row?;
                if note.is_live_at(now) {
                    live_id_set.insert(note.id.clone());
                    live_notes.push((note, preview));
                }
            }
        }

        let explicit_note = if let Some(nid) = req_note_id {
            match live_notes.iter().find(|(n, _)| n.id == nid) {
                Some((note, _)) => Some(note.clone()),
                None => return Err(VaultError::NoteNotLive(nid.to_string())),
            }
        } else {
            None
        };

        let mut proposals_by_note: HashMap<String, Vec<Proposal>> =
            HashMap::with_capacity(live_notes.len());
        {
            let mut stmt = tx.prepare(
                "
                SELECT p.id, p.note_id, p.source, p.kind, p.content, p.status, p.created
                FROM proposals p
                JOIN notes n ON n.id = p.note_id
                WHERE (n.live = 1 OR (n.live_until_us IS NOT NULL AND n.live_until_us > ?1))
                  AND p.status IN ('pending', 'accepted', 'dismissed')
                ORDER BY p.created DESC, p.id DESC
                ",
            )?;
            let rows = stmt.query_map(params![now_us], map_proposal_row)?;
            for row in rows {
                let prop = row?;
                if live_id_set.contains(&prop.note_id) {
                    proposals_by_note
                        .entry(prop.note_id.clone())
                        .or_default()
                        .push(prop);
                }
            }
        }

        let search_hits = match query.map(str::trim).filter(|s| !s.is_empty()) {
            Some(q) => Some(search_notes_on_conn(
                &tx,
                q,
                workspace,
                true,
                max_hits,
                0,
                now,
            )?),
            None => None,
        };

        Ok(LiveVaultSnapshot {
            live_notes,
            proposals_by_note,
            search_hits,
            explicit_note,
        })
    }

    pub fn search_notes(
        &self,
        query: &str,
        workspace: Option<&str>,
        live_only: bool,
        limit: usize,
    ) -> VaultResult<Vec<NoteSummary>> {
        self.search_notes_with_offset(query, workspace, live_only, limit, 0)
    }

    pub fn search_notes_with_offset(
        &self,
        query: &str,
        workspace: Option<&str>,
        live_only: bool,
        limit: usize,
        offset: usize,
    ) -> VaultResult<Vec<NoteSummary>> {
        let mut conn = self.connect()?;
        self.sync_from_disk_on_conn(&mut conn)?;
        search_notes_on_conn(&conn, query, workspace, live_only, limit, offset, Utc::now())
    }

    pub fn add_proposal(
        &self,
        note_id: &str,
        source: &str,
        kind: ProposalKind,
        content: &str,
    ) -> VaultResult<Proposal> {
        let path = self.note_path(note_id)?;
        let trimmed_content = content.trim();
        if trimmed_content.is_empty() {
            return Err(VaultError::InvalidProposal(
                "Proposal content cannot be empty.".to_string(),
            ));
        }
        if trimmed_content.len() > MAX_PROPOSAL_CONTENT_BYTES {
            return Err(VaultError::InvalidProposal(format!(
                "Proposal content exceeds maximum length of {MAX_PROPOSAL_CONTENT_BYTES} bytes."
            )));
        }

        let clean_source = {
            let s = source.trim();
            if s.is_empty() {
                "Antigravity".to_string()
            } else {
                truncate_utf8_bytes(s, MAX_PROPOSAL_SOURCE_BYTES).to_string()
            }
        };
        let norm_content = normalize_proposal_content(trimmed_content);
        let norm_hash = sha256_hex(norm_content.as_bytes());
        let legacy_raw_hash = sha256_hex(trimmed_content.as_bytes());
        let now = Utc::now();
        let now_str = now.to_rfc3339();
        let pending_ttl_cutoff = now - chrono::Duration::days(PROPOSAL_PENDING_TTL_DAYS);
        let dismiss_cooldown_cutoff = now - chrono::Duration::days(PROPOSAL_DISMISS_COOLDOWN_DAYS);

        // Fast-fail case-mismatched NTFS filenames before opening SQLite or starting a write tx.
        let expected_file_name = format!("{note_id}.md");
        if let Ok(file_meta) = fs::metadata(&path) {
            if file_meta.is_file() && !path_matches_exact_filename(&path, &expected_file_name) {
                return Err(VaultError::NoteNotFound(note_id.to_string()));
            }
        }

        let mut conn = self.connect()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

        // Re-verify note existence, disk freshness, and Wall-5 Live status strictly inside
        // the IMMEDIATE write transaction so concurrent Local toggles or deletions cannot race.
        let live_note = match self.refresh_note_in_tx(&tx, note_id, &path)? {
            TxNoteState::Fresh(note) => note,
            TxNoteState::MissingNoWrite => {
                return Err(VaultError::NoteNotFound(note_id.to_string()));
            }
            TxNoteState::MissingCleaned => {
                tx.commit()?;
                return Err(VaultError::NoteNotFound(note_id.to_string()));
            }
            TxNoteState::NotLiveNoWrite => {
                return Err(VaultError::NoteNotLive(note_id.to_string()));
            }
            TxNoteState::NotLiveCleaned => {
                tx.commit()?;
                return Err(VaultError::NoteNotLive(note_id.to_string()));
            }
            TxNoteState::InvalidIdNoWrite(bad_id) => {
                return Err(VaultError::InvalidId(bad_id));
            }
            TxNoteState::InvalidIdCleaned(bad_id) => {
                tx.commit()?;
                return Err(VaultError::InvalidId(bad_id));
            }
        };
        if !live_note.is_live_at(now) {
            tx.commit()?;
            return Err(VaultError::NoteNotLive(note_id.to_string()));
        }

        // 1. Auto-expire stale pending proposals on this note older than PROPOSAL_PENDING_TTL_DAYS.
        //    Uses status='expired' (NOT 'dismissed') so automatic TTL expiration never triggers
        //    the 7-day user-dismissal cooldown or masquerades as an explicit user rejection.
        let stale_pending_ids: Vec<String> = {
            let mut stmt = tx.prepare(
                "SELECT id, created FROM proposals WHERE note_id = ?1 AND status = 'pending'",
            )?;
            let rows = stmt.query_map(params![note_id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?;
            let mut expired = Vec::new();
            for row in rows {
                let (pid, created_str) = row?;
                if parse_rfc3339_utc(&created_str).is_some_and(|dt| dt < pending_ttl_cutoff) {
                    expired.push(pid);
                }
            }
            expired
        };
        for stale_id in stale_pending_ids {
            tx.execute(
                "UPDATE proposals SET status = 'expired', updated_at = ?1 WHERE id = ?2 AND status = 'pending'",
                params![now_str, stale_id],
            )?;
        }

        // 2. Deduplicate pending proposals on (note_id, kind) using normalized content hash
        //    (matching both normalized SHA-256 and legacy pre-migration raw SHA-256 / content).
        let pending_dup: Option<Proposal> = {
            let mut stmt = tx.prepare(
                "
                SELECT id, note_id, source, kind, content, status, created, content_sha256
                FROM proposals
                WHERE note_id = ?1
                  AND status = 'pending'
                  AND kind = ?2
                ORDER BY created DESC, id DESC
                ",
            )?;
            let rows = stmt.query_map(params![note_id, kind.as_str()], |r| {
                Ok((map_proposal_row(r)?, r.get::<_, Option<String>>(7)?))
            })?;
            let mut found = None;
            for row in rows {
                let (prop, stored_hash) = row?;
                let matches = stored_hash.as_deref() == Some(norm_hash.as_str())
                    || stored_hash.as_deref() == Some(legacy_raw_hash.as_str())
                    || normalize_proposal_content(&prop.content) == norm_content;
                if matches {
                    found = Some(prop);
                    break;
                }
            }
            found
        };

        if let Some(dup) = pending_dup {
            tx.execute(
                "UPDATE proposals SET content_sha256 = ?1 WHERE id = ?2 AND (content_sha256 IS NULL OR content_sha256 != ?1)",
                params![norm_hash, dup.id],
            )?;
            tx.commit()?;
            return Ok(dup);
        }

        // 3. Enforce 7-day dismissal cooldown: suppress re-creation of recently dismissed
        //    whispers with equivalent normalized content on the same (note_id, kind).
        let suppressed_dismissed: Option<Proposal> = {
            let mut stmt = tx.prepare(
                "
                SELECT id, note_id, source, kind, content, status, created, content_sha256, dismissed_at
                FROM proposals
                WHERE note_id = ?1
                  AND status = 'dismissed'
                  AND kind = ?2
                ORDER BY COALESCE(dismissed_at, created) DESC, id DESC
                ",
            )?;
            let rows = stmt.query_map(params![note_id, kind.as_str()], |r| {
                Ok((
                    map_proposal_row(r)?,
                    r.get::<_, Option<String>>(7)?,
                    r.get::<_, Option<String>>(8)?,
                ))
            })?;
            let mut found = None;
            for row in rows {
                let (prop, stored_hash, dismissed_at) = row?;
                let matches = stored_hash.as_deref() == Some(norm_hash.as_str())
                    || stored_hash.as_deref() == Some(legacy_raw_hash.as_str())
                    || normalize_proposal_content(&prop.content) == norm_content;
                if !matches {
                    continue;
                }
                let effective_ts = dismissed_at
                    .as_deref()
                    .and_then(parse_rfc3339_utc)
                    .or_else(|| parse_rfc3339_utc(&prop.created));
                if effective_ts.is_some_and(|dt| dt >= dismiss_cooldown_cutoff) {
                    found = Some(prop);
                    break;
                }
            }
            found
        };

        if let Some(suppressed) = suppressed_dismissed {
            tx.execute(
                "UPDATE proposals SET content_sha256 = ?1 WHERE id = ?2 AND (content_sha256 IS NULL OR content_sha256 != ?1)",
                params![norm_hash, suppressed.id],
            )?;
            tx.commit()?;
            return Ok(suppressed);
        }

        // 4. Enforce per-note pending cap by auto-evicting oldest excess pending proposals.
        //    Uses status='evicted' (NOT 'dismissed') so cap eviction never triggers the
        //    7-day user-dismissal cooldown or masquerades as an explicit user rejection.
        let existing_pending_ids: Vec<String> = {
            let mut stmt = tx.prepare(
                "SELECT id FROM proposals WHERE note_id = ?1 AND status = 'pending' ORDER BY created DESC, id DESC",
            )?;
            let rows = stmt.query_map(params![note_id], |r| r.get::<_, String>(0))?;
            let mut ids = Vec::new();
            for row in rows {
                ids.push(row?);
            }
            ids
        };
        if existing_pending_ids.len() >= MAX_PENDING_PROPOSALS_PER_NOTE {
            for overflow_id in &existing_pending_ids[MAX_PENDING_PROPOSALS_PER_NOTE - 1..] {
                tx.execute(
                    "UPDATE proposals SET status = 'evicted', updated_at = ?1 WHERE id = ?2 AND status = 'pending'",
                    params![now_str, overflow_id],
                )?;
            }
        }

        let proposal = Proposal {
            id: Uuid::now_v7().to_string(),
            note_id: note_id.to_string(),
            source: clean_source,
            kind,
            content: trimmed_content.to_string(),
            status: ProposalStatus::Pending,
            created: now_str,
        };

        tx.execute(
            "
            INSERT INTO proposals (id, note_id, source, kind, content, content_sha256, status, created, dismissed_at, updated_at)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL, ?8)
            ",
            params![
                proposal.id,
                proposal.note_id,
                proposal.source,
                proposal.kind.as_str(),
                proposal.content,
                norm_hash,
                proposal.status.as_str(),
                proposal.created,
            ],
        )?;
        tx.commit()?;
        self.touch_proposal_stamp_best_effort();
        Ok(proposal)
    }

    pub fn list_proposals(
        &self,
        note_id: &str,
        status_filter: Option<ProposalStatus>,
    ) -> VaultResult<Vec<Proposal>> {
        let conn = self.connect()?;
        list_proposals_on_conn(&conn, note_id, status_filter)
    }

    /// Strictly read-only lookup of a proposal's raw SQLite status string
    /// (`pending | accepted | dismissed | expired | evicted`). Performs zero DB writes.
    pub fn proposal_raw_status(&self, proposal_id: &str) -> VaultResult<Option<String>> {
        let Some(conn) = self.connect_readonly()? else {
            return Ok(None);
        };
        let status: Option<String> = conn
            .query_row(
                "SELECT status FROM proposals WHERE id = ?1",
                params![proposal_id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(status)
    }

    /// Strictly read-only, Wall-5-safe lookup of proposal lifecycle status by `[ref:<tag>]`.
    /// Opens `.index.db` with `SQLITE_OPEN_READ_ONLY` + `PRAGMA query_only = ON` (zero writes),
    /// verifies live status both in SQLite and against on-disk frontmatter (closing TOCTOU),
    /// and reports `"not_found"` identically for missing tags and proposals on Private/non-Live notes.
    pub fn lookup_live_ref_tag_statuses(
        &self,
        ref_tags: &[String],
    ) -> VaultResult<BTreeMap<String, RefTagReceipt>> {
        let mut requested: Vec<(String, String)> = Vec::new();
        let mut seen_keys: HashSet<String> = HashSet::new();
        for raw in ref_tags {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            if seen_keys.insert(trimmed.to_string()) {
                requested.push((trimmed.to_string(), format!("[ref:{}]", trimmed.to_ascii_lowercase())));
            }
        }

        let mut results: BTreeMap<String, RefTagReceipt> = BTreeMap::new();
        for (orig, _) in &requested {
            results.insert(
                orig.clone(),
                RefTagReceipt {
                    status: "not_found".to_string(),
                    proposal_id: None,
                    updated_at: None,
                },
            );
        }
        if requested.is_empty() {
            return Ok(results);
        }

        let Some(conn) = self.connect_readonly()? else {
            return Ok(results);
        };

        let prop_cols = table_columns(&conn, "proposals")?;
        if !prop_cols.contains("status") {
            return Ok(results);
        }
        let note_cols = table_columns(&conn, "notes")?;
        if !note_cols.contains("live") {
            return Ok(results);
        }
        let updated_expr = if prop_cols.contains("updated_at") && prop_cols.contains("dismissed_at") {
            "COALESCE(p.updated_at, p.dismissed_at, p.created)"
        } else if prop_cols.contains("dismissed_at") {
            "COALESCE(p.dismissed_at, p.created)"
        } else {
            "p.created"
        };

        let now = Utc::now();
        let now_us = now.timestamp_micros();
        let has_v2_live_until =
            note_cols.contains("live_until") && note_cols.contains("live_until_us");
        let (live_until_select, where_clause) = if has_v2_live_until {
            (
                "n.live_until",
                "WHERE (n.live = 1 OR (n.live_until_us IS NOT NULL AND n.live_until_us > ?1))",
            )
        } else {
            ("NULL", "WHERE n.live = 1")
        };
        let sql = format!(
            "
            SELECT p.id, p.note_id, p.source, p.content, p.status, p.created, {updated_expr},
                   n.live, {live_until_select}
            FROM proposals p
            JOIN notes n ON n.id = p.note_id
            {where_clause}
            ORDER BY p.created DESC, p.id DESC
            "
        );
        let mut stmt = conn.prepare(&sql)?;
        let query_params: &[&dyn rusqlite::ToSql] = if has_v2_live_until {
            &[&now_us]
        } else {
            &[]
        };
        let rows = stmt.query_map(query_params, |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, i64>(7)? != 0,
                r.get::<_, Option<String>>(8)?,
            ))
        })?;

        // Cache read-only disk verification per note_id so a recently-flipped Private note
        // on disk is excluded immediately with zero SQLite writes.
        let mut disk_live_cache: HashMap<String, bool> = HashMap::new();
        // Track best match per requested ref_tag: (updated_us, created_us, status_rank, id, status, updated_at)
        let mut best_by_tag: HashMap<String, (i64, i64, u8, String, String, String)> =
            HashMap::new();

        for row in rows {
            let (pid, note_id, source, content, raw_status, created, updated_at, db_live, db_live_until) =
                row?;
            let db_is_live = db_live
                || db_live_until
                    .as_deref()
                    .and_then(parse_rfc3339_utc)
                    .is_some_and(|dt| dt > now);
            if !db_is_live {
                continue;
            }

            let hay = format!("{} {}", content, source).to_ascii_lowercase();
            let mut matched_tags: Vec<&str> = Vec::new();
            for (orig, needle) in &requested {
                if hay.contains(needle.as_str()) {
                    matched_tags.push(orig.as_str());
                }
            }
            if matched_tags.is_empty() {
                continue;
            }

            let note_live_on_disk = *disk_live_cache.entry(note_id.clone()).or_insert_with(|| {
                let Ok(path) = self.note_path(&note_id) else {
                    return false;
                };
                if !path_matches_exact_filename(&path, &format!("{note_id}.md")) {
                    return false;
                }
                let Ok(file_meta) = fs::metadata(&path) else {
                    return false;
                };
                if !file_meta.is_file() {
                    return false;
                }
                let Ok(mut file) = File::open(&path) else {
                    return false;
                };
                let mut peek_buf = [0u8; FRONTMATTER_PEEK_MAX_BYTES];
                let (peek, peek_len) =
                    peek_frontmatter_from_file(&mut file, &note_id, &mut peek_buf);
                let meta = match peek {
                    FrontmatterPeek::NotLiveOrInvalid => return false,
                    FrontmatterPeek::HeaderOnly(meta) => meta,
                    FrontmatterPeek::CompleteFile(raw) => {
                        let without_bom = raw.trim_start_matches('\u{FEFF}');
                        let normalized = normalize_line_endings(without_bom);
                        let Some((header, _)) = split_frontmatter(normalized.as_ref()) else {
                            return false;
                        };
                        parse_frontmatter_header(header, &note_id, "")
                    }
                    FrontmatterPeek::NeedsFullRead => {
                        let Some(raw) = finish_reading_utf8_file(
                            &mut file,
                            &peek_buf[..peek_len],
                            file_meta.len(),
                        ) else {
                            return false;
                        };
                        let (meta, _) = parse_markdown(&raw, &note_id, "");
                        meta
                    }
                };
                meta.id == note_id && meta.is_live_at(now)
            });
            if !note_live_on_disk {
                continue;
            }

            let norm_status = match raw_status.trim().to_ascii_lowercase().as_str() {
                "pending" => "pending",
                "accepted" => "accepted",
                "dismissed" => "dismissed",
                "expired" => "expired",
                "evicted" => "evicted",
                _ => continue,
            };
            let st_rank: u8 = match norm_status {
                "accepted" => 5,
                "dismissed" => 4,
                "pending" => 3,
                "expired" => 2,
                "evicted" => 1,
                _ => 0,
            };
            let upd_us = parse_rfc3339_utc(&updated_at)
                .map(|dt| dt.timestamp_micros())
                .unwrap_or(i64::MIN);
            let crt_us = parse_rfc3339_utc(&created)
                .map(|dt| dt.timestamp_micros())
                .unwrap_or(i64::MIN);

            for tag in matched_tags {
                let cand = (
                    upd_us,
                    crt_us,
                    st_rank,
                    pid.clone(),
                    norm_status.to_string(),
                    updated_at.clone(),
                );
                let replace = match best_by_tag.get(tag) {
                    None => true,
                    Some(cur) => {
                        (cand.0, cand.1, cand.2, cand.3.as_str())
                            > (cur.0, cur.1, cur.2, cur.3.as_str())
                    }
                };
                if replace {
                    best_by_tag.insert(tag.to_string(), cand);
                }
            }
        }

        for (tag, (_, _, _, pid, st, upd)) in best_by_tag {
            results.insert(
                tag,
                RefTagReceipt {
                    status: st,
                    proposal_id: Some(pid),
                    updated_at: Some(upd),
                },
            );
        }
        Ok(results)
    }

    pub fn accept_proposal(&self, proposal_id: &str) -> VaultResult<Note> {
        self.accept_proposal_with_hook(proposal_id, |_, _| {})
    }

    /// Transactionally and idempotently accept a pending proposal (safe against double-click / concurrent accept).
    pub fn accept_proposal_with_hook<F>(
        &self,
        proposal_id: &str,
        on_before_write: F,
    ) -> VaultResult<Note>
    where
        F: FnOnce(&str, &str),
    {
        let mut conn = self.connect()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

        let proposal: Proposal = tx
            .query_row(
                "SELECT id, note_id, source, kind, content, status, created FROM proposals WHERE id = ?1",
                params![proposal_id],
                map_proposal_row,
            )
            .optional()?
            .ok_or_else(|| VaultError::ProposalNotFound(proposal_id.to_string()))?;

        // Atomic CAS guard: only transitions once from pending -> accepted.
        let accept_now = Utc::now().to_rfc3339();
        let claimed = tx.execute(
            "UPDATE proposals SET status = 'accepted', updated_at = ?2 WHERE id = ?1 AND status = 'pending'",
            params![proposal_id, accept_now],
        )?;
        if claimed == 0 {
            // Already accepted or dismissed: strictly idempotent, never re-apply body mutation.
            drop(tx);
            return self.get_note(&proposal.note_id);
        }

        let path = self.note_path(&proposal.note_id)?;
        let current = match self.refresh_note_in_tx(&tx, &proposal.note_id, &path)? {
            TxNoteState::Fresh(note) => note,
            TxNoteState::MissingNoWrite => {
                return Err(VaultError::NoteNotFound(proposal.note_id));
            }
            TxNoteState::MissingCleaned => {
                tx.commit()?;
                return Err(VaultError::NoteNotFound(proposal.note_id));
            }
            TxNoteState::NotLiveNoWrite => {
                return Err(VaultError::NoteNotLive(proposal.note_id));
            }
            TxNoteState::NotLiveCleaned => {
                tx.commit()?;
                return Err(VaultError::NoteNotLive(proposal.note_id));
            }
            TxNoteState::InvalidIdNoWrite(bad_id) => {
                return Err(VaultError::InvalidId(bad_id));
            }
            TxNoteState::InvalidIdCleaned(bad_id) => {
                tx.commit()?;
                return Err(VaultError::InvalidId(bad_id));
            }
        };
        let merged_body = merge_proposal_into_body(&current.body, &proposal);
        let now = Utc::now().to_rfc3339();
        let next_meta = NoteMeta {
            id: current.id.clone(),
            live: current.live,
            live_until: current.live_until.clone(),
            workspace: current.workspace.clone(),
            pinned: current.pinned,
            created: current.created.clone(),
            updated: now,
        };

        let content = serialize_markdown(&next_meta, &merged_body);
        let content_sha256 = sha256_hex(content.as_bytes());
        on_before_write(&next_meta.id, &content_sha256);

        self.write_file_atomic(&next_meta.id, &path, content.as_bytes())?;
        let (mtime_ns, size) = fs::metadata(&path)
            .map(|m| file_stat(&m))
            .unwrap_or((0, content.len() as i64));

        let title = derive_title(&merged_body);
        let preview = derive_preview(&merged_body);
        let file_path = path.to_string_lossy().to_string();
        upsert_note_in_tx(
            &tx,
            &next_meta,
            &title,
            &preview,
            &merged_body,
            &file_path,
            Some(mtime_ns),
            Some(size),
            Some(&content_sha256),
        )?;
        let pending_proposals: usize = tx.query_row(
            "SELECT COUNT(*) FROM proposals WHERE note_id = ?1 AND status = 'pending'",
            params![&next_meta.id],
            |r| r.get::<_, i64>(0),
        )? as usize;

        tx.commit()?;
        self.touch_proposal_stamp_best_effort();
        Ok(Note {
            id: next_meta.id,
            title,
            body: merged_body,
            live: next_meta.live,
            live_until: next_meta.live_until,
            workspace: next_meta.workspace,
            pinned: next_meta.pinned,
            created: next_meta.created,
            updated: next_meta.updated,
            file_path,
            pending_proposals,
        })
    }

    pub fn dismiss_proposal(&self, proposal_id: &str) -> VaultResult<()> {
        let mut conn = self.connect()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let now_str = Utc::now().to_rfc3339();
        let affected = tx.execute(
            "UPDATE proposals SET status = 'dismissed', dismissed_at = ?2, updated_at = ?2 WHERE id = ?1 AND status = 'pending'",
            params![proposal_id, now_str],
        )?;
        if affected == 0 {
            let existing_status: Option<String> = tx
                .query_row(
                    "SELECT status FROM proposals WHERE id = ?1",
                    params![proposal_id],
                    |r| r.get(0),
                )
                .optional()?;
            match existing_status.as_deref() {
                None => return Err(VaultError::ProposalNotFound(proposal_id.to_string())),
                Some("dismissed") => return Ok(()),
                Some(other) => {
                    return Err(VaultError::InvalidProposal(format!(
                        "Cannot dismiss proposal '{proposal_id}' because its status is already '{other}'."
                    )));
                }
            }
        }
        tx.commit()?;
        self.touch_proposal_stamp_best_effort();
        Ok(())
    }

    fn refresh_note_in_tx(
        &self,
        tx: &rusqlite::Transaction<'_>,
        id: &str,
        path: &Path,
    ) -> VaultResult<TxNoteState> {
        let expected_file_name = format!("{id}.md");
        match fs::metadata(path) {
            Ok(file_meta) if file_meta.is_file() => {
                if !path_matches_exact_filename(path, &expected_file_name) {
                    if has_stale_note_rows(tx, id)? {
                        delete_note_rows_in_tx(tx, id)?;
                        return Ok(TxNoteState::MissingCleaned);
                    }
                    return Ok(TxNoteState::MissingNoWrite);
                }

                let (mtime_ns, size) = file_stat(&file_meta);
                let raw = fs::read_to_string(path)?;
                let content_sha256 = sha256_hex(raw.as_bytes());
                let fallback_ts = metadata_modified_iso(&file_meta);
                let (meta, body) = parse_markdown(&raw, id, &fallback_ts);
                if meta.id != id || !is_valid_note_id(&meta.id) {
                    // Check liveness BEFORE returning error and NEVER leak `meta.id` in errors,
                    // while purging any previously-indexed stale rows so Private notes can never
                    // linger in `notes` / `notes_fts` (Wall-5 invariant).
                    if !meta.is_live_at(Utc::now()) {
                        if has_stale_note_rows(tx, id)? {
                            delete_note_rows_in_tx(tx, id)?;
                            return Ok(TxNoteState::NotLiveCleaned);
                        }
                        return Ok(TxNoteState::NotLiveNoWrite);
                    }
                    if has_stale_note_rows(tx, id)? {
                        delete_note_rows_in_tx(tx, id)?;
                        return Ok(TxNoteState::InvalidIdCleaned(id.to_string()));
                    }
                    return Ok(TxNoteState::InvalidIdNoWrite(id.to_string()));
                }

                let existing = query_note_with_stat(tx, id)?;
                let needs_upsert = match &existing {
                    Some((_, Some(db_mtime), Some(db_size), Some(db_sha))) => {
                        *db_mtime != mtime_ns || *db_size != size || db_sha != &content_sha256
                    }
                    _ => true,
                };

                let title = derive_title(&body);
                let file_path = path.to_string_lossy().to_string();
                if needs_upsert {
                    let preview = derive_preview(&body);
                    upsert_note_in_tx(
                        tx,
                        &meta,
                        &title,
                        &preview,
                        &body,
                        &file_path,
                        Some(mtime_ns),
                        Some(size),
                        Some(&content_sha256),
                    )?;
                }

                let pending_proposals: usize = tx.query_row(
                    "SELECT COUNT(*) FROM proposals WHERE note_id = ?1 AND status = 'pending'",
                    params![id],
                    |r| r.get::<_, i64>(0),
                )? as usize;

                Ok(TxNoteState::Fresh(Note {
                    id: meta.id,
                    title,
                    body,
                    live: meta.live,
                    live_until: meta.live_until,
                    workspace: meta.workspace,
                    pinned: meta.pinned,
                    created: meta.created,
                    updated: meta.updated,
                    file_path,
                    pending_proposals,
                }))
            }
            Ok(_) | Err(_) => {
                if has_stale_note_rows(tx, id)? {
                    delete_note_rows_in_tx(tx, id)?;
                    Ok(TxNoteState::MissingCleaned)
                } else {
                    Ok(TxNoteState::MissingNoWrite)
                }
            }
        }
    }

    fn write_and_index<F>(
        &self,
        meta: &NoteMeta,
        body: &str,
        on_before_write: F,
    ) -> VaultResult<()>
    where
        F: FnOnce(&str, &str),
    {
        let path = self.note_path(&meta.id)?;
        let content = serialize_markdown(meta, body);
        let content_sha256 = sha256_hex(content.as_bytes());

        let mut conn = self.connect()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

        // Register self-write hash BEFORE writing to disk.
        on_before_write(&meta.id, &content_sha256);

        self.write_file_atomic(&meta.id, &path, content.as_bytes())?;
        let (mtime_ns, size) = fs::metadata(&path)
            .map(|m| file_stat(&m))
            .unwrap_or((0, content.len() as i64));

        let title = derive_title(body);
        let preview = derive_preview(body);
        upsert_note_in_tx(
            &tx,
            meta,
            &title,
            &preview,
            body,
            &path.to_string_lossy(),
            Some(mtime_ns),
            Some(size),
            Some(&content_sha256),
        )?;
        tx.commit()?;
        Ok(())
    }

    fn write_file_atomic(&self, id: &str, path: &Path, content: &[u8]) -> VaultResult<()> {
        let nonce = TMP_NONCE.fetch_add(1, Ordering::Relaxed);
        let tmp_path = self
            .root
            .join(format!(".{}.{}.{}.tmp", id, std::process::id(), nonce));

        {
            let mut file = OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&tmp_path)?;
            file.write_all(content)?;
            file.sync_all()?;
        }

        #[cfg(windows)]
        {
            let mut last_err: Option<std::io::Error> = None;
            for attempt in 0..5usize {
                match move_file_replace_atomic(&tmp_path, path) {
                    Ok(()) => return Ok(()),
                    Err(err) => {
                        let is_retryable = matches!(err.raw_os_error(), Some(32) | Some(5))
                            || err.kind() == std::io::ErrorKind::PermissionDenied;
                        if !is_retryable {
                            let _ = fs::remove_file(&tmp_path);
                            return Err(err.into());
                        }
                        last_err = Some(err);
                        if attempt + 1 < 5 {
                            std::thread::sleep(Duration::from_millis(15));
                        }
                    }
                }
            }
            let _ = fs::remove_file(&tmp_path);
            Err(last_err
                .unwrap_or_else(|| std::io::Error::other("MoveFileExW atomic rename failed"))
                .into())
        }

        #[cfg(not(windows))]
        {
            let mut last_err: Option<std::io::Error> = None;
            for attempt in 0..5usize {
                match fs::rename(&tmp_path, path) {
                    Ok(()) => return Ok(()),
                    Err(err) => {
                        let is_retryable = matches!(
                            err.kind(),
                            std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::WouldBlock
                        );
                        if !is_retryable {
                            let _ = fs::remove_file(&tmp_path);
                            return Err(err.into());
                        }
                        last_err = Some(err);
                        if attempt + 1 < 5 {
                            std::thread::sleep(Duration::from_millis(15));
                        }
                    }
                }
            }
            let _ = fs::remove_file(&tmp_path);
            Err(last_err
                .unwrap_or_else(|| std::io::Error::other("atomic rename failed"))
                .into())
        }
    }

    fn touch_proposal_stamp(&self) -> VaultResult<()> {
        let ts = Utc::now().timestamp_nanos_opt().unwrap_or(0).to_string();
        self.write_file_atomic("proposals-stamp", &self.stamp_path(), ts.as_bytes())
    }

    fn touch_proposal_stamp_best_effort(&self) {
        if let Err(err) = self.touch_proposal_stamp() {
            eprintln!("[engram-core] failed to atomically update {STAMP_FILE_NAME}: {err}");
        }
    }
}

#[cfg(windows)]
fn move_file_replace_atomic(src: &Path, dst: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
    const MOVEFILE_WRITE_THROUGH: u32 = 0x8;
    #[link(name = "kernel32")]
    extern "system" {
        fn MoveFileExW(
            lp_existing_file_name: *const u16,
            lp_new_file_name: *const u16,
            dw_flags: u32,
        ) -> i32;
    }
    let src_w: Vec<u16> = src
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let dst_w: Vec<u16> = dst
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let ok = unsafe {
        MoveFileExW(
            src_w.as_ptr(),
            dst_w.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if ok != 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

fn list_proposals_on_conn(
    conn: &Connection,
    note_id: &str,
    status_filter: Option<ProposalStatus>,
) -> VaultResult<Vec<Proposal>> {
    let status_str = status_filter.map(|s| s.as_str().to_string());
    let mut stmt = conn.prepare(
        "
        SELECT id, note_id, source, kind, content, status, created
        FROM proposals
        WHERE note_id = ?1
          AND (
                (?2 IS NULL AND status IN ('pending', 'accepted', 'dismissed'))
                OR status = ?2
              )
        ORDER BY created DESC
        ",
    )?;
    let rows = stmt.query_map(params![note_id, status_str], map_proposal_row)?;
    let mut list = Vec::new();
    for row in rows {
        list.push(row?);
    }
    Ok(list)
}

/// Verify exact case-sensitive on-disk filename match via canonical path resolution.
/// Prevents NTFS case-insensitive lookups from matching `SecretRoadmap.md` via `"secretroadmap"`.
fn path_matches_exact_filename(path: &Path, expected_file_name: &str) -> bool {
    let Ok(canonical) = fs::canonicalize(path) else {
        return false;
    };
    canonical.file_name() == Some(OsStr::new(expected_file_name))
}

fn has_stale_note_rows(conn: &Connection, id: &str) -> rusqlite::Result<bool> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM notes WHERE id = ?1 UNION ALL SELECT 1 FROM proposals WHERE note_id = ?1 LIMIT 1",
            params![id],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

fn delete_note_rows_in_tx(tx: &rusqlite::Transaction<'_>, id: &str) -> rusqlite::Result<()> {
    let note_rowid: Option<i64> = tx
        .query_row("SELECT rowid FROM notes WHERE id = ?1", params![id], |r| {
            r.get(0)
        })
        .optional()?;
    tx.execute("DELETE FROM proposals WHERE note_id = ?1", params![id])?;
    tx.execute("DELETE FROM notes WHERE id = ?1", params![id])?;
    let mut removed = 0usize;
    if let Some(rid) = note_rowid {
        removed = tx.execute(
            "DELETE FROM notes_fts WHERE rowid = ?1 AND id = ?2",
            params![rid, id],
        )?;
    }
    if removed == 0 {
        tx.execute("DELETE FROM notes_fts WHERE id = ?1", params![id])?;
    }
    Ok(())
}

fn proposals_has_cascade_fk(conn: &Connection) -> rusqlite::Result<bool> {
    let mut stmt = conn.prepare("PRAGMA foreign_key_list(proposals)")?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, String>(6)?,
        ))
    })?;
    for row in rows {
        let (table, from, on_delete) = row?;
        if table.eq_ignore_ascii_case("notes")
            && from.eq_ignore_ascii_case("note_id")
            && on_delete.eq_ignore_ascii_case("CASCADE")
        {
            return Ok(true);
        }
    }
    Ok(false)
}

fn table_columns(conn: &Connection, table: &str) -> rusqlite::Result<HashSet<String>> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
    let mut cols = HashSet::new();
    for row in rows {
        cols.insert(row?);
    }
    Ok(cols)
}

fn schema_is_current(conn: &Connection) -> rusqlite::Result<bool> {
    let mut stmt = conn.prepare("SELECT type, name FROM sqlite_master WHERE type IN ('table', 'index')")?;
    let mut tables = HashSet::new();
    let mut indexes = HashSet::new();
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    for row in rows {
        let (ty, name) = row?;
        if ty == "table" {
            tables.insert(name);
        } else if ty == "index" {
            indexes.insert(name);
        }
    }
    if !tables.contains("notes")
        || !tables.contains("notes_fts")
        || !tables.contains("proposals")
        || !indexes.contains("idx_proposals_note_status")
        || !indexes.contains("idx_proposals_dedup")
    {
        return Ok(false);
    }
    let note_cols = table_columns(conn, "notes")?;
    for col in [
        "live_until",
        "live_until_us",
        "file_mtime_ns",
        "file_size",
        "content_sha256",
    ] {
        if !note_cols.contains(col) {
            return Ok(false);
        }
    }
    let prop_cols = table_columns(conn, "proposals")?;
    if !prop_cols.contains("content_sha256")
        || !prop_cols.contains("dismissed_at")
        || !prop_cols.contains("updated_at")
    {
        return Ok(false);
    }
    proposals_has_cascade_fk(conn)
}

fn search_notes_on_conn(
    conn: &Connection,
    query: &str,
    workspace: Option<&str>,
    live_only: bool,
    limit: usize,
    offset: usize,
    now: chrono::DateTime<Utc>,
) -> VaultResult<Vec<NoteSummary>> {
    let trimmed = query.trim();
    let clamped_limit = limit.clamp(1, 100);
    let Ok(sql_offset) = i64::try_from(offset) else {
        return Ok(Vec::new());
    };
    if trimmed.is_empty() {
        let all = list_notes_on_conn(conn, workspace, live_only)?;
        return Ok(all.into_iter().skip(offset).take(clamped_limit).collect());
    }

    let ws_filter = workspace.map(str::trim).filter(|s| !s.is_empty());
    let now_us = now.timestamp_micros();

    if let Some(fts_query) = build_fts_query(trimmed) {
        let sql = "
            SELECT n.id, n.title, n.preview, n.live, n.live_until, n.workspace, n.pinned,
                   n.created, n.updated,
                   (SELECT COUNT(*) FROM proposals p WHERE p.note_id = n.id AND p.status = 'pending')
            FROM notes_fts f
            JOIN notes n ON n.id = f.id
            WHERE notes_fts MATCH ?1
              AND (?2 = 0 OR n.live = 1 OR (n.live_until_us IS NOT NULL AND n.live_until_us > ?3))
              AND (?4 IS NULL OR lower(COALESCE(n.workspace, '')) = lower(?4))
            ORDER BY bm25(notes_fts, 0.0, 4.0, 1.0, 2.0), n.updated DESC
            LIMIT ?5 OFFSET ?6
        ";

        let mut stmt = conn.prepare(sql)?;
        let rows = stmt.query_map(
            params![
                fts_query,
                if live_only { 1 } else { 0 },
                now_us,
                ws_filter,
                clamped_limit as i64,
                sql_offset
            ],
            map_note_summary_row,
        );

        if let Ok(iter) = rows {
            let mut results = Vec::new();
            let mut fts_ok = true;
            for row in iter {
                match row {
                    Ok(item) => {
                        if !live_only || item.is_live_at(now) {
                            results.push(item);
                        }
                    }
                    Err(_) => {
                        fts_ok = false;
                        break;
                    }
                }
            }
            if fts_ok {
                return Ok(results);
            }
        }
    }

    // Escaped LIKE fallback for pure-punctuation queries or FTS syntax fallback.
    let escaped = escape_like_pattern(&trimmed.to_lowercase());
    let pattern = format!("%{escaped}%");
    let mut fallback = conn.prepare(
        "
        SELECT n.id, n.title, n.preview, n.live, n.live_until, n.workspace, n.pinned,
               n.created, n.updated,
               (SELECT COUNT(*) FROM proposals p WHERE p.note_id = n.id AND p.status = 'pending')
        FROM notes n
        WHERE (
            lower(n.title) LIKE ?1 ESCAPE '\\'
            OR lower(n.body) LIKE ?1 ESCAPE '\\'
            OR lower(COALESCE(n.workspace, '')) LIKE ?1 ESCAPE '\\'
        )
          AND (?2 = 0 OR n.live = 1 OR (n.live_until_us IS NOT NULL AND n.live_until_us > ?3))
          AND (?4 IS NULL OR lower(COALESCE(n.workspace, '')) = lower(?4))
        ORDER BY n.updated DESC
        LIMIT ?5 OFFSET ?6
        ",
    )?;
    let iter = fallback.query_map(
        params![
            pattern,
            if live_only { 1 } else { 0 },
            now_us,
            ws_filter,
            clamped_limit as i64,
            offset as i64
        ],
        map_note_summary_row,
    )?;
    let mut results = Vec::new();
    for row in iter {
        let item = row?;
        if !live_only || item.is_live_at(now) {
            results.push(item);
        }
    }
    Ok(results)
}

fn list_notes_on_conn(
    conn: &Connection,
    workspace: Option<&str>,
    live_only: bool,
) -> VaultResult<Vec<NoteSummary>> {
    let ws_filter = workspace.map(str::trim).filter(|s| !s.is_empty());
    let now = Utc::now();
    let now_us = now.timestamp_micros();

    let sql = "
        SELECT n.id, n.title, n.preview, n.live, n.live_until, n.workspace, n.pinned,
               n.created, n.updated,
               (SELECT COUNT(*) FROM proposals p WHERE p.note_id = n.id AND p.status = 'pending')
        FROM notes n
        WHERE (?1 = 0 OR n.live = 1 OR (n.live_until_us IS NOT NULL AND n.live_until_us > ?2))
          AND (?3 IS NULL OR lower(COALESCE(n.workspace, '')) = lower(?3))
        ORDER BY n.pinned DESC, n.updated DESC
    ";
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map(
        params![if live_only { 1 } else { 0 }, now_us, ws_filter],
        map_note_summary_row,
    )?;

    let mut results = Vec::new();
    for row in rows {
        let item = row?;
        if !live_only || item.is_live_at(now) {
            results.push(item);
        }
    }
    Ok(results)
}

type NoteWithStat = (Note, Option<i64>, Option<i64>, Option<String>);

fn query_note_with_stat(conn: &Connection, id: &str) -> rusqlite::Result<Option<NoteWithStat>> {
    conn.query_row(
        "
        SELECT n.id, n.title, n.body, n.live, n.live_until, n.workspace, n.pinned,
               n.created, n.updated, n.file_path,
               (SELECT COUNT(*) FROM proposals p WHERE p.note_id = n.id AND p.status = 'pending'),
               n.file_mtime_ns, n.file_size, n.content_sha256
        FROM notes n
        WHERE n.id = ?1
        ",
        params![id],
        |r| {
            Ok((
                Note {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    body: r.get(2)?,
                    live: r.get::<_, i64>(3)? != 0,
                    live_until: r.get(4)?,
                    workspace: r.get(5)?,
                    pinned: r.get::<_, i64>(6)? != 0,
                    created: r.get(7)?,
                    updated: r.get(8)?,
                    file_path: r.get(9)?,
                    pending_proposals: r.get::<_, i64>(10)? as usize,
                },
                r.get::<_, Option<i64>>(11)?,
                r.get::<_, Option<i64>>(12)?,
                r.get::<_, Option<String>>(13)?,
            ))
        },
    )
    .optional()
}

fn map_note_summary_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<NoteSummary> {
    Ok(NoteSummary {
        id: r.get(0)?,
        title: r.get(1)?,
        preview: r.get(2)?,
        live: r.get::<_, i64>(3)? != 0,
        live_until: r.get(4)?,
        workspace: r.get(5)?,
        pinned: r.get::<_, i64>(6)? != 0,
        created: r.get(7)?,
        updated: r.get(8)?,
        pending_proposals: r.get::<_, i64>(9)? as usize,
    })
}

fn map_proposal_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Proposal> {
    let kind_str: String = r.get(3)?;
    let st_str: String = r.get(5)?;
    let status = match st_str.trim().to_ascii_lowercase().as_str() {
        "pending" => ProposalStatus::Pending,
        "accepted" => ProposalStatus::Accepted,
        "dismissed" | "expired" | "evicted" => ProposalStatus::Dismissed,
        _ => ProposalStatus::parse(&st_str),
    };
    Ok(Proposal {
        id: r.get(0)?,
        note_id: r.get(1)?,
        source: r.get(2)?,
        kind: ProposalKind::parse(&kind_str),
        content: r.get(4)?,
        status,
        created: r.get(6)?,
    })
}

#[allow(clippy::too_many_arguments)]
fn upsert_note_in_tx(
    tx: &rusqlite::Transaction<'_>,
    meta: &NoteMeta,
    title: &str,
    preview: &str,
    body: &str,
    file_path: &str,
    file_mtime_ns: Option<i64>,
    file_size: Option<i64>,
    content_sha256: Option<&str>,
) -> rusqlite::Result<()> {
    let live_until_us = meta
        .live_until
        .as_deref()
        .and_then(parse_rfc3339_utc)
        .map(|dt| dt.timestamp_micros());

    let existed_before: bool = tx
        .query_row("SELECT 1 FROM notes WHERE id = ?1", params![meta.id], |_| {
            Ok(())
        })
        .optional()?
        .is_some();

    tx.execute(
        "
        INSERT INTO notes (
            id, title, preview, body, live, live_until, live_until_us,
            workspace, pinned, created, updated, file_path,
            file_mtime_ns, file_size, content_sha256
        )
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
        ON CONFLICT(id) DO UPDATE SET
            title = excluded.title,
            preview = excluded.preview,
            body = excluded.body,
            live = excluded.live,
            live_until = excluded.live_until,
            live_until_us = excluded.live_until_us,
            workspace = excluded.workspace,
            pinned = excluded.pinned,
            created = excluded.created,
            updated = excluded.updated,
            file_path = excluded.file_path,
            file_mtime_ns = excluded.file_mtime_ns,
            file_size = excluded.file_size,
            content_sha256 = excluded.content_sha256
        ",
        params![
            meta.id,
            title,
            preview,
            body,
            if meta.live { 1 } else { 0 },
            meta.live_until,
            live_until_us,
            meta.workspace,
            if meta.pinned { 1 } else { 0 },
            meta.created,
            meta.updated,
            file_path,
            file_mtime_ns,
            file_size,
            content_sha256,
        ],
    )?;

    // Anchor `notes_fts.rowid == notes.rowid` for O(log N) primary-key B-tree deletes/upserts,
    // falling back cleanly if a pre-existing legacy DB holds a different `id` at `note_rowid`.
    let note_rowid: i64 = tx.query_row(
        "SELECT rowid FROM notes WHERE id = ?1",
        params![meta.id],
        |r| r.get(0),
    )?;
    let fts_owner: Option<String> = tx
        .query_row(
            "SELECT id FROM notes_fts WHERE rowid = ?1",
            params![note_rowid],
            |r| r.get(0),
        )
        .optional()?;
    let workspace_str = meta.workspace.as_deref().unwrap_or("");
    match fts_owner.as_deref() {
        Some(owner) if owner == meta.id => {
            tx.execute(
                "DELETE FROM notes_fts WHERE rowid = ?1",
                params![note_rowid],
            )?;
            tx.execute(
                "INSERT INTO notes_fts (rowid, id, title, body, workspace) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![note_rowid, meta.id, title, body, workspace_str],
            )?;
        }
        None => {
            if existed_before {
                // Legacy row existed under a different rowid; remove once and re-anchor to `note_rowid`.
                tx.execute("DELETE FROM notes_fts WHERE id = ?1", params![meta.id])?;
            }
            tx.execute(
                "INSERT INTO notes_fts (rowid, id, title, body, workspace) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![note_rowid, meta.id, title, body, workspace_str],
            )?;
        }
        Some(_) => {
            // Scrambled legacy DB where another note occupies `note_rowid`: stay constraint-safe.
            tx.execute("DELETE FROM notes_fts WHERE id = ?1", params![meta.id])?;
            tx.execute(
                "INSERT INTO notes_fts (id, title, body, workspace) VALUES (?1, ?2, ?3, ?4)",
                params![meta.id, title, body, workspace_str],
            )?;
        }
    }
    Ok(())
}

fn merge_proposal_into_body(body: &str, proposal: &Proposal) -> String {
    match proposal.kind {
        ProposalKind::Title => {
            let heading = if proposal.content.starts_with('#') {
                proposal.content.clone()
            } else {
                format!("# {}", proposal.content)
            };
            let normalized = body.replace("\r\n", "\n");
            let lines: Vec<&str> = normalized.lines().collect();
            if let Some(first_non_empty) = lines.iter().position(|l| !l.trim().is_empty()) {
                if lines[first_non_empty].trim_start().starts_with('#') {
                    let rest = lines[first_non_empty + 1..].join("\n");
                    if rest.trim().is_empty() {
                        format!("{heading}\n")
                    } else {
                        format!("{heading}\n{}\n", rest.trim_end())
                    }
                } else {
                    let trimmed_body = normalized.trim_start_matches('\n').trim_end();
                    format!("{heading}\n\n{trimmed_body}\n")
                }
            } else {
                format!("{heading}\n")
            }
        }
        ProposalKind::Task => {
            let line = if proposal.content.starts_with("- [") {
                proposal.content.clone()
            } else {
                format!("- [ ] {}", proposal.content)
            };
            append_block(body, &line)
        }
        _ => append_block(body, &proposal.content),
    }
}

fn append_block(existing: &str, addition: &str) -> String {
    let base = existing.trim_end();
    if base.is_empty() {
        format!("{}\n", addition.trim())
    } else {
        format!("{base}\n\n{}\n", addition.trim())
    }
}

/// Split punctuation-delimited identifiers (e.g. `session.ts:84`, `api_client.py`, `src/store.rs`)
/// into separate FTS5 adjacent phrase terms instead of concatenating them.
fn build_fts_query(raw: &str) -> Option<String> {
    let mut clauses = Vec::new();
    for segment in raw.split_whitespace() {
        let subtokens: Vec<&str> = segment
            .split(|c: char| !c.is_alphanumeric())
            .filter(|s| !s.is_empty())
            .collect();
        if subtokens.is_empty() {
            continue;
        }
        if subtokens.len() == 1 {
            clauses.push(format!("\"{}\"*", subtokens[0]));
        } else {
            // FTS5 phrase adjacency (`+`) with prefix wildcard on the final subtoken
            let last_idx = subtokens.len() - 1;
            let parts: Vec<String> = subtokens
                .iter()
                .enumerate()
                .map(|(idx, tok)| {
                    if idx == last_idx {
                        format!("\"{tok}\"*")
                    } else {
                        format!("\"{tok}\"")
                    }
                })
                .collect();
            clauses.push(format!("({})", parts.join(" + ")));
        }
    }

    if clauses.is_empty() {
        None
    } else {
        Some(clauses.join(" AND "))
    }
}

fn escape_like_pattern(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for c in input.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '%' => out.push_str("\\%"),
            '_' => out.push_str("\\_"),
            other => out.push(other),
        }
    }
    out
}

fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut idx = max_bytes;
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    &s[..idx]
}

fn resolve_entry_file_meta(entry: &fs::DirEntry) -> Option<fs::Metadata> {
    let meta = entry.metadata().ok()?;
    if meta.file_type().is_symlink() {
        let target_meta = fs::metadata(entry.path()).ok()?;
        return target_meta.is_file().then_some(target_meta);
    }
    meta.is_file().then_some(meta)
}

fn readonly_meta_matches(
    meta: &NoteMeta,
    stem: &str,
    now: chrono::DateTime<Utc>,
    ws_filter: Option<&str>,
) -> bool {
    if meta.id != stem || !is_valid_note_id(&meta.id) {
        return false;
    }
    if !meta.is_live_at(now) {
        return false;
    }
    if let Some(ws) = ws_filter {
        let matches_ws = meta
            .workspace
            .as_deref()
            .is_some_and(|w| w.eq_ignore_ascii_case(ws));
        if !matches_ws {
            return false;
        }
    }
    true
}

enum FrontmatterPeek {
    CompleteFile(String),
    HeaderOnly(NoteMeta),
    NeedsFullRead,
    NotLiveOrInvalid,
}

enum PrefixInspect {
    HeaderOnly(NoteMeta),
    NeedsMorePeek,
    NotLiveOrInvalid,
}

fn read_up_to(file: &mut File, buf: &mut [u8]) -> io::Result<(usize, bool)> {
    let mut total = 0usize;
    while total < buf.len() {
        match file.read(&mut buf[total..]) {
            Ok(0) => return Ok((total, true)),
            Ok(n) => total += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok((total, false))
}

fn inspect_frontmatter_prefix(bytes: &[u8], stem: &str) -> PrefixInspect {
    let valid_str = match std::str::from_utf8(bytes) {
        Ok(s) => s,
        Err(err) => {
            if err.error_len().is_some() {
                return PrefixInspect::NotLiveOrInvalid;
            }
            match std::str::from_utf8(&bytes[..err.valid_up_to()]) {
                Ok(s) => s,
                Err(_) => return PrefixInspect::NotLiveOrInvalid,
            }
        }
    };

    // Drop a lone trailing `\r` so we never split a `\r\n` boundary across the peek window.
    let safe_str = valid_str.strip_suffix('\r').unwrap_or(valid_str);
    let without_bom = safe_str.trim_start_matches('\u{FEFF}');
    if without_bom.is_empty() {
        return PrefixInspect::NeedsMorePeek;
    }

    if let Some(first_nl) = without_bom.find(['\n', '\r']) {
        let first_line = &without_bom[..first_nl];
        if first_line.trim_end_matches([' ', '\t']) != "---" {
            return PrefixInspect::NotLiveOrInvalid;
        }
    } else {
        let could_be_opener = matches!(without_bom, "-" | "--")
            || (without_bom.starts_with("---")
                && without_bom[3..].bytes().all(|b| b == b' ' || b == b'\t'));
        return if could_be_opener {
            PrefixInspect::NeedsMorePeek
        } else {
            PrefixInspect::NotLiveOrInvalid
        };
    }

    let normalized = normalize_line_endings(without_bom);
    if let Some(header) = split_closed_frontmatter_prefix(normalized.as_ref()) {
        let meta = parse_frontmatter_header(header, stem, "");
        return PrefixInspect::HeaderOnly(meta);
    }

    PrefixInspect::NeedsMorePeek
}

fn peek_frontmatter_from_file(
    file: &mut File,
    stem: &str,
    buf: &mut [u8; FRONTMATTER_PEEK_MAX_BYTES],
) -> (FrontmatterPeek, usize) {
    let Ok((n1, eof1)) = read_up_to(file, &mut buf[..FRONTMATTER_PEEK_INITIAL_BYTES]) else {
        return (FrontmatterPeek::NotLiveOrInvalid, 0);
    };
    if eof1 {
        return match std::str::from_utf8(&buf[..n1]) {
            Ok(s) => (FrontmatterPeek::CompleteFile(s.to_string()), n1),
            Err(_) => (FrontmatterPeek::NotLiveOrInvalid, n1),
        };
    }

    match inspect_frontmatter_prefix(&buf[..n1], stem) {
        PrefixInspect::HeaderOnly(meta) => return (FrontmatterPeek::HeaderOnly(meta), n1),
        PrefixInspect::NotLiveOrInvalid => return (FrontmatterPeek::NotLiveOrInvalid, n1),
        PrefixInspect::NeedsMorePeek => {}
    }

    let Ok((n2, eof2)) = read_up_to(file, &mut buf[n1..FRONTMATTER_PEEK_MAX_BYTES]) else {
        return (FrontmatterPeek::NotLiveOrInvalid, n1);
    };
    let total = n1 + n2;
    if eof2 {
        return match std::str::from_utf8(&buf[..total]) {
            Ok(s) => (FrontmatterPeek::CompleteFile(s.to_string()), total),
            Err(_) => (FrontmatterPeek::NotLiveOrInvalid, total),
        };
    }

    match inspect_frontmatter_prefix(&buf[..total], stem) {
        PrefixInspect::HeaderOnly(meta) => (FrontmatterPeek::HeaderOnly(meta), total),
        PrefixInspect::NotLiveOrInvalid => (FrontmatterPeek::NotLiveOrInvalid, total),
        PrefixInspect::NeedsMorePeek => (FrontmatterPeek::NeedsFullRead, total),
    }
}

fn finish_reading_utf8_file(file: &mut File, prefix: &[u8], expected_len: u64) -> Option<String> {
    let cap = usize::try_from(expected_len)
        .unwrap_or(prefix.len())
        .max(prefix.len());
    let mut full_bytes = Vec::with_capacity(cap);
    full_bytes.extend_from_slice(prefix);
    file.read_to_end(&mut full_bytes).ok()?;
    String::from_utf8(full_bytes).ok()
}

fn file_stat(meta: &fs::Metadata) -> (i64, i64) {
    let size = meta.len() as i64;
    let mtime_ns = meta
        .modified()
        .ok()
        .and_then(|st| st.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos().min(i64::MAX as u128) as i64)
        .unwrap_or(0);
    (mtime_ns, size)
}

fn metadata_modified_iso(meta: &fs::Metadata) -> String {
    meta.modified()
        .map(|st| chrono::DateTime::<Utc>::from(st).to_rfc3339())
        .unwrap_or_else(|_| Utc::now().to_rfc3339())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration as ChronoDuration;
    use std::sync::{Arc, Barrier};
    use tempfile::TempDir;

    #[test]
    fn crud_fts_and_proposals_flow() {
        let dir = TempDir::new().unwrap();
        let store = VaultStore::open(dir.path()).unwrap();

        let note = store
            .create_note(
                Some("# Auth caching\n\nKeep session lookup in an LRU cache.".into()),
                Some("engram".into()),
                true,
            )
            .unwrap();
        assert_eq!(note.title, "Auth caching");
        assert!(note.live);

        let _private = store
            .create_note(
                Some("# Private scratch\n\nSecret LRU ideas.".into()),
                None,
                false,
            )
            .unwrap();

        let live_hits = store.search_notes("LRU", None, true, 10).unwrap();
        assert_eq!(live_hits.len(), 1);
        assert_eq!(live_hits[0].id, note.id);

        let all_hits = store.search_notes("LRU", None, false, 10).unwrap();
        assert_eq!(all_hits.len(), 2);

        let prop = store
            .add_proposal(
                &note.id,
                "Antigravity · auth-refactor",
                ProposalKind::Insight,
                "session.ts:84 already rotates refresh tokens on 401.",
            )
            .unwrap();
        let before = store.get_note(&note.id).unwrap();
        assert_eq!(before.pending_proposals, 1);
        assert!(!before.body.contains("session.ts:84"));

        let after = store.accept_proposal(&prop.id).unwrap();
        assert_eq!(after.pending_proposals, 0);
        assert!(after.body.contains("session.ts:84"));

        let prop2 = store
            .add_proposal(&note.id, "Antigravity", ProposalKind::Task, "Add unit tests")
            .unwrap();
        store.dismiss_proposal(&prop2.id).unwrap();
        assert!(store
            .list_proposals(&note.id, Some(ProposalStatus::Pending))
            .unwrap()
            .is_empty());
    }

    #[test]
    fn bm25_ranks_title_above_workspace_above_body() {
        // Kills Mutant M1 (BM25 weight misalignment / inversion).
        let dir = TempDir::new().unwrap();
        let store = VaultStore::open(dir.path()).unwrap();

        // Oldest timestamp: H1 Title match
        let title_md = "---\nid: note_title\nlive: true\nworkspace: alpha\npinned: false\ncreated: \"2026-01-01T00:00:00Z\"\nupdated: \"2026-01-01T00:00:00Z\"\n---\n\n# Quasar Engine\n\nGeneral design overview.\n";
        // Middle timestamp: Workspace match
        let ws_md = "---\nid: note_workspace\nlive: true\nworkspace: quasar\npinned: false\ncreated: \"2026-06-01T00:00:00Z\"\nupdated: \"2026-06-01T00:00:00Z\"\n---\n\n# Routing Overview\n\nGeneral design overview.\n";
        // Newest timestamp: Body-only match
        let body_md = "---\nid: note_body\nlive: true\nworkspace: gamma\npinned: false\ncreated: \"2026-12-01T00:00:00Z\"\nupdated: \"2026-12-01T00:00:00Z\"\n---\n\n# Miscellaneous Notes\n\nThis paragraph mentions quasar once in the body.\n";

        fs::write(dir.path().join("note_title.md"), title_md).unwrap();
        fs::write(dir.path().join("note_workspace.md"), ws_md).unwrap();
        fs::write(dir.path().join("note_body.md"), body_md).unwrap();

        let hits = store.search_notes("quasar", None, true, 10).unwrap();
        assert_eq!(hits.len(), 3);
        assert_eq!(hits[0].id, "note_title", "H1 title must outrank workspace & body");
        assert_eq!(hits[1].id, "note_workspace", "workspace must outrank body");
        assert_eq!(hits[2].id, "note_body", "body-only match must rank last");
    }

    #[test]
    fn fts_matches_punctuated_code_identifiers_and_escapes_like() {
        let dir = TempDir::new().unwrap();
        let store = VaultStore::open(dir.path()).unwrap();

        let code_note = store
            .create_note(
                Some("# Debug log\n\nCheck session.ts:84 and api_client.py inside src/store.rs (contact ops@example.com) 100% done.\n".into()),
                Some("engram".into()),
                true,
            )
            .unwrap();
        let _other = store
            .create_note(
                Some("# Unrelated\n\nCompletely ordinary prose about gardening.\n".into()),
                None,
                true,
            )
            .unwrap();

        for query in [
            "session.ts:84",
            "api_client.py",
            "src/store.rs",
            "ops@example.com",
        ] {
            let hits = store.search_notes(query, None, true, 10).unwrap();
            assert_eq!(hits.len(), 1, "expected 1 hit for query {query:?}");
            assert_eq!(hits[0].id, code_note.id);
        }

        // Pure punctuation `%` in LIKE fallback must be escaped so it does NOT match unrelated notes
        let pct_hits = store.search_notes("%", None, true, 10).unwrap();
        assert_eq!(pct_hits.len(), 1);
        assert_eq!(pct_hits[0].id, code_note.id);

        // Underscore `_` must NOT match arbitrary single character
        let under_hits = store.search_notes("_", None, true, 10).unwrap();
        assert_eq!(under_hits.len(), 1);
        assert_eq!(under_hits[0].id, code_note.id);
    }

    #[test]
    fn zero_write_steady_state_sync_and_list_live_full() {
        let dir = TempDir::new().unwrap();
        let store = VaultStore::open(dir.path()).unwrap();

        store
            .create_note(Some("# Live A\n\nAlpha body".into()), Some("ws".into()), true)
            .unwrap();
        store
            .create_note(Some("# Local B\n\nPrivate body".into()), Some("ws".into()), false)
            .unwrap();

        // Warm once to guarantee steady state
        let warm = store.sync_from_disk_stats().unwrap();
        assert_eq!(warm.files_read, 0);
        assert_eq!(warm.write_tx_count, 0);

        let db_path = dir.path().join(INDEX_DB_NAME);
        let wal_path = dir.path().join(format!("{INDEX_DB_NAME}-wal"));
        let before_header = fs::read(&db_path).unwrap();
        let before_change_counter = &before_header[24..28];
        let before_wal = fs::read(&wal_path).unwrap_or_default();

        // Repeated steady-state reads must perform 0 file reads and 0 write transactions
        for _ in 0..5 {
            let stats = store.sync_from_disk_stats().unwrap();
            assert_eq!(stats.files_scanned, 2);
            assert_eq!(stats.files_read, 0);
            assert_eq!(stats.upserted, 0);
            assert_eq!(stats.deleted, 0);
            assert_eq!(stats.write_tx_count, 0);

            let live_full = store.list_live_full_notes(None).unwrap();
            assert_eq!(live_full.len(), 1);
            assert_eq!(live_full[0].title, "Live A");
        }

        let after_header = fs::read(&db_path).unwrap();
        let after_change_counter = &after_header[24..28];
        let after_wal = fs::read(&wal_path).unwrap_or_default();
        assert_eq!(
            before_change_counter, after_change_counter,
            ".index.db change counter must not advance during steady-state reads"
        );
        assert_eq!(
            before_wal, after_wal,
            ".index.db-wal must not be written during steady-state reads"
        );
    }

    #[test]
    fn rejects_mismatched_and_traversal_frontmatter_ids() {
        let dir = TempDir::new().unwrap();
        let store = VaultStore::open(dir.path()).unwrap();

        let good = store
            .create_note(Some("# Good Note\n\nSafe content".into()), None, true)
            .unwrap();

        // Mismatched ID inside frontmatter
        fs::write(
            dir.path().join("mismatch.md"),
            "---\nid: different_id\nlive: true\n---\n\n# Poison attempt\n",
        )
        .unwrap();
        // Path traversal ID inside frontmatter
        fs::write(
            dir.path().join("traversal.md"),
            "---\nid: \"../escape\"\nlive: true\n---\n\n# Traversal attempt\n",
        )
        .unwrap();

        store.sync_from_disk().unwrap();
        let all = store.list_notes(None, false).unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].id, good.id);

        assert!(store.get_note("mismatch").is_err());
        assert!(store.get_note("traversal").is_err());
        assert!(store.get_note("../escape").is_err());
    }

    #[test]
    fn live_until_active_and_expired_in_store() {
        let dir = TempDir::new().unwrap();
        let store = VaultStore::open(dir.path()).unwrap();

        let future = (Utc::now() + ChronoDuration::minutes(15)).to_rfc3339();
        let past = (Utc::now() - ChronoDuration::minutes(5)).to_rfc3339();

        let active = store
            .create_note(Some("# Ephemeral Active\n\nTemporary live".into()), None, false)
            .unwrap();
        let active = store
            .update_note(
                &active.id,
                UpdateNotePatch {
                    live: Some(false),
                    live_until: Some(Some(future)),
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(!active.live);
        assert!(active.is_live_now());

        let expired = store
            .create_note(Some("# Ephemeral Expired\n\nShould be private".into()), None, false)
            .unwrap();
        let expired = store
            .update_note(
                &expired.id,
                UpdateNotePatch {
                    live: Some(false),
                    live_until: Some(Some(past)),
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(!expired.live);
        assert!(!expired.is_live_now());

        let live_list = store.list_notes(None, true).unwrap();
        assert_eq!(live_list.len(), 1);
        assert_eq!(live_list[0].id, active.id);

        let full_list = store.list_live_full_notes(None).unwrap();
        assert_eq!(full_list.len(), 1);
        assert_eq!(full_list[0].id, active.id);

        let search_hits = store.search_notes("Ephemeral", None, true, 10).unwrap();
        assert_eq!(search_hits.len(), 1);
        assert_eq!(search_hits[0].id, active.id);

        // Clearing live_until via Some(None) returns note to private immediately
        let cleared = store
            .update_note(
                &active.id,
                UpdateNotePatch {
                    live_until: Some(None),
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(cleared.live_until.is_none());
        assert!(!cleared.is_live_now());
        assert!(store.list_notes(None, true).unwrap().is_empty());
    }

    #[test]
    fn accept_proposal_is_idempotent_sequentially_and_concurrently() {
        let dir = TempDir::new().unwrap();
        let store = Arc::new(VaultStore::open(dir.path()).unwrap());

        let note = store
            .create_note(Some("# Base Note\n\nOriginal paragraph.".into()), None, true)
            .unwrap();
        let prop = store
            .add_proposal(
                &note.id,
                "Antigravity",
                ProposalKind::Insight,
                "UNIQUE_TOKEN_42",
            )
            .unwrap();

        // Sequential double-accept
        let n1 = store.accept_proposal(&prop.id).unwrap();
        let n2 = store.accept_proposal(&prop.id).unwrap();
        assert_eq!(n1.body.matches("UNIQUE_TOKEN_42").count(), 1);
        assert_eq!(n2.body.matches("UNIQUE_TOKEN_42").count(), 1);

        // Concurrent accept across 4 threads
        let prop2 = store
            .add_proposal(
                &note.id,
                "Antigravity",
                ProposalKind::Task,
                "CONCURRENT_TASK_99",
            )
            .unwrap();
        let barrier = Arc::new(Barrier::new(4));
        let mut handles = Vec::new();
        for _ in 0..4 {
            let s = Arc::clone(&store);
            let b = Arc::clone(&barrier);
            let pid = prop2.id.clone();
            handles.push(std::thread::spawn(move || {
                b.wait();
                s.accept_proposal(&pid).unwrap()
            }));
        }
        for h in handles {
            let _ = h.join().unwrap();
        }
        let final_note = store.get_note(&note.id).unwrap();
        assert_eq!(final_note.body.matches("CONCURRENT_TASK_99").count(), 1);
    }

    #[test]
    fn title_proposal_replaces_h1_after_leading_blank_lines() {
        let dir = TempDir::new().unwrap();
        let store = VaultStore::open(dir.path()).unwrap();

        let note = store
            .create_note(
                Some("\n\n# Old Heading\n\nBody paragraph stays intact.".into()),
                None,
                true,
            )
            .unwrap();
        let prop = store
            .add_proposal(&note.id, "Antigravity", ProposalKind::Title, "Crisp New Title")
            .unwrap();
        let updated = store.accept_proposal(&prop.id).unwrap();
        assert!(!updated.body.contains("Old Heading"));
        assert!(updated.body.starts_with("# Crisp New Title\n"));
        assert!(updated.body.contains("Body paragraph stays intact."));
    }

    #[test]
    fn proposal_dedup_and_length_cap() {
        let dir = TempDir::new().unwrap();
        let store = VaultStore::open(dir.path()).unwrap();
        let note = store
            .create_note(Some("# Dedup Note\n\nBody".into()), None, true)
            .unwrap();

        let p1 = store
            .add_proposal(&note.id, "Agent A", ProposalKind::Insight, "Same insight")
            .unwrap();
        let p2 = store
            .add_proposal(&note.id, "Agent B", ProposalKind::Insight, "  Same insight  ")
            .unwrap();
        assert_eq!(p1.id, p2.id, "pending duplicate must return existing proposal");
        assert_eq!(
            store
                .list_proposals(&note.id, Some(ProposalStatus::Pending))
                .unwrap()
                .len(),
            1
        );

        // Different kind is NOT deduplicated
        let p3 = store
            .add_proposal(&note.id, "Agent A", ProposalKind::Task, "Same insight")
            .unwrap();
        assert_ne!(p1.id, p3.id);

        // Oversized proposal is rejected cleanly
        let huge = "x".repeat(MAX_PROPOSAL_CONTENT_BYTES + 1);
        let err = store.add_proposal(&note.id, "Agent A", ProposalKind::Insight, &huge);
        assert!(matches!(err, Err(VaultError::InvalidProposal(_))));
    }

    #[test]
    fn migrates_legacy_v1_schema_idempotently() {
        let dir = TempDir::new().unwrap();
        let db_path = dir.path().join(INDEX_DB_NAME);
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.execute_batch(
                "
                CREATE TABLE notes (
                    id TEXT PRIMARY KEY,
                    title TEXT NOT NULL,
                    preview TEXT NOT NULL,
                    body TEXT NOT NULL,
                    live INTEGER NOT NULL DEFAULT 1,
                    workspace TEXT,
                    pinned INTEGER NOT NULL DEFAULT 0,
                    created TEXT NOT NULL,
                    updated TEXT NOT NULL,
                    file_path TEXT NOT NULL
                );
                CREATE VIRTUAL TABLE notes_fts USING fts5(
                    id UNINDEXED, title, body, workspace, tokenize = 'unicode61'
                );
                CREATE TABLE proposals (
                    id TEXT PRIMARY KEY,
                    note_id TEXT NOT NULL,
                    source TEXT NOT NULL,
                    kind TEXT NOT NULL DEFAULT 'insight',
                    content TEXT NOT NULL,
                    status TEXT NOT NULL DEFAULT 'pending',
                    created TEXT NOT NULL
                );
                ",
            )
            .unwrap();
        }
        fs::write(
            dir.path().join("legacy_note.md"),
            "---\nid: legacy_note\nlive: true\n---\n\n# Legacy Migrated\n\nBody text\n",
        )
        .unwrap();

        let store = VaultStore::open(dir.path()).unwrap();
        let live = store.list_live_full_notes(None).unwrap();
        assert_eq!(live.len(), 1);
        assert_eq!(live[0].id, "legacy_note");

        // Re-opening is idempotent and steady-state zero-write
        let store2 = VaultStore::open(dir.path()).unwrap();
        let stats = store2.sync_from_disk_stats().unwrap();
        assert_eq!(stats.files_read, 0);
        assert_eq!(stats.write_tx_count, 0);
    }

    #[test]
    fn concurrent_legacy_v1_migration_succeeds_without_duplicate_column_error() {
        let dir = TempDir::new().unwrap();
        let db_path = dir.path().join(INDEX_DB_NAME);
        {
            let conn = Connection::open(&db_path).unwrap();
            conn.pragma_update(None, "journal_mode", "WAL").unwrap();
            conn.execute_batch(
                "
                CREATE TABLE notes (
                    id TEXT PRIMARY KEY,
                    title TEXT NOT NULL,
                    preview TEXT NOT NULL,
                    body TEXT NOT NULL,
                    live INTEGER NOT NULL DEFAULT 1,
                    workspace TEXT,
                    pinned INTEGER NOT NULL DEFAULT 0,
                    created TEXT NOT NULL,
                    updated TEXT NOT NULL,
                    file_path TEXT NOT NULL
                );
                CREATE VIRTUAL TABLE notes_fts USING fts5(
                    id UNINDEXED, title, body, workspace, tokenize = 'unicode61'
                );
                CREATE TABLE proposals (
                    id TEXT PRIMARY KEY,
                    note_id TEXT NOT NULL,
                    source TEXT NOT NULL,
                    kind TEXT NOT NULL DEFAULT 'insight',
                    content TEXT NOT NULL,
                    status TEXT NOT NULL DEFAULT 'pending',
                    created TEXT NOT NULL
                );
                ",
            )
            .unwrap();
        }
        fs::write(
            dir.path().join("concurrent_note.md"),
            "---\nid: concurrent_note\nlive: true\n---\n\n# Concurrent Migration\n\nSafe.\n",
        )
        .unwrap();

        let root = Arc::new(dir.path().to_path_buf());
        let barrier = Arc::new(Barrier::new(4));
        let mut handles = Vec::new();
        for _ in 0..4 {
            let r = Arc::clone(&root);
            let b = Arc::clone(&barrier);
            handles.push(std::thread::spawn(move || {
                b.wait();
                let s = VaultStore::open(r.as_path()).expect("concurrent v1 open must succeed");
                s.list_notes(None, true).unwrap()
            }));
        }
        for h in handles {
            let notes = h.join().unwrap();
            assert_eq!(notes.len(), 1);
            assert_eq!(notes[0].id, "concurrent_note");
        }
    }

    #[test]
    fn orphaned_proposals_deleted_across_all_cleanup_paths_and_fk_cascade() {
        let dir = TempDir::new().unwrap();
        let store = VaultStore::open(dir.path()).unwrap();

        // Verify PRAGMA foreign_keys = ON and ON DELETE CASCADE are active on new DBs
        {
            let conn = store.connect().unwrap();
            let fk_on: i64 = conn
                .pragma_query_value(None, "foreign_keys", |r| r.get(0))
                .unwrap();
            assert_eq!(fk_on, 1, "PRAGMA foreign_keys must be enabled");
            assert!(proposals_has_cascade_fk(&conn).unwrap());
        }

        // Cleanup Path 1: sync_from_disk removes deleted note AND its proposals
        let n1 = store
            .create_note(Some("# Path 1\n\nBody".into()), None, true)
            .unwrap();
        store
            .add_proposal(&n1.id, "Antigravity", ProposalKind::Insight, "orphan-1")
            .unwrap();
        fs::remove_file(store.note_path(&n1.id).unwrap()).unwrap();
        store.sync_from_disk().unwrap();
        assert!(store.list_proposals(&n1.id, None).unwrap().is_empty());

        // Cleanup Path 2: get_note on mismatched frontmatter ID removes note AND its proposals
        let n2 = store
            .create_note(Some("# Path 2\n\nBody".into()), None, true)
            .unwrap();
        store
            .add_proposal(&n2.id, "Antigravity", ProposalKind::Task, "orphan-2")
            .unwrap();
        fs::write(
            store.note_path(&n2.id).unwrap(),
            "---\nid: mismatched_id\nlive: true\n---\n\n# Poisoned\n",
        )
        .unwrap();
        assert!(matches!(store.get_note(&n2.id), Err(VaultError::InvalidId(_))));
        assert!(store.list_proposals(&n2.id, None).unwrap().is_empty());

        // Cleanup Path 3: get_note on externally deleted file removes note AND its proposals
        let n3 = store
            .create_note(Some("# Path 3\n\nBody".into()), None, true)
            .unwrap();
        store
            .add_proposal(&n3.id, "Antigravity", ProposalKind::Link, "orphan-3")
            .unwrap();
        fs::remove_file(store.note_path(&n3.id).unwrap()).unwrap();
        assert!(matches!(
            store.get_note(&n3.id),
            Err(VaultError::NoteNotFound(_))
        ));
        assert!(store.list_proposals(&n3.id, None).unwrap().is_empty());

        // Direct SQLite ON DELETE CASCADE check (even without explicit DELETE FROM proposals)
        let n4 = store
            .create_note(Some("# Path 4\n\nBody".into()), None, true)
            .unwrap();
        store
            .add_proposal(&n4.id, "Antigravity", ProposalKind::Insight, "cascade-4")
            .unwrap();
        {
            let conn = store.connect().unwrap();
            conn.execute("DELETE FROM notes WHERE id = ?1", params![n4.id])
                .unwrap();
        }
        assert!(store.list_proposals(&n4.id, None).unwrap().is_empty());

        // Legacy v1 DB migration upgrades proposals table to ON DELETE CASCADE & purges pre-existing orphans
        let legacy_dir = TempDir::new().unwrap();
        let legacy_db = legacy_dir.path().join(INDEX_DB_NAME);
        fs::write(
            legacy_dir.path().join("kept_note.md"),
            "---\nid: kept_note\nlive: true\n---\n\n# Kept\n\nValid body.\n",
        )
        .unwrap();
        {
            let conn = Connection::open(&legacy_db).unwrap();
            conn.execute_batch(
                "
                CREATE TABLE notes (
                    id TEXT PRIMARY KEY, title TEXT NOT NULL, preview TEXT NOT NULL,
                    body TEXT NOT NULL, live INTEGER NOT NULL DEFAULT 1, workspace TEXT,
                    pinned INTEGER NOT NULL DEFAULT 0, created TEXT NOT NULL,
                    updated TEXT NOT NULL, file_path TEXT NOT NULL
                );
                CREATE VIRTUAL TABLE notes_fts USING fts5(
                    id UNINDEXED, title, body, workspace, tokenize = 'unicode61'
                );
                CREATE TABLE proposals (
                    id TEXT PRIMARY KEY, note_id TEXT NOT NULL, source TEXT NOT NULL,
                    kind TEXT NOT NULL DEFAULT 'insight', content TEXT NOT NULL,
                    status TEXT NOT NULL DEFAULT 'pending', created TEXT NOT NULL
                );
                INSERT INTO notes (id, title, preview, body, live, workspace, pinned, created, updated, file_path)
                VALUES ('kept_note', 'Kept', 'Valid body.', '# Kept\n\nValid body.\n', 1, NULL, 0,
                        '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', 'kept_note.md');
                INSERT INTO proposals (id, note_id, source, kind, content, status, created)
                VALUES ('p_valid', 'kept_note', 'Agent', 'insight', 'Keep me', 'pending', '2026-01-01T00:00:00Z'),
                       ('p_orphan', 'ghost_note', 'Agent', 'insight', 'Drop me', 'pending', '2026-01-01T00:00:00Z');
                ",
            )
            .unwrap();
        }
        let migrated = VaultStore::open(legacy_dir.path()).unwrap();
        assert_eq!(migrated.list_proposals("kept_note", None).unwrap().len(), 1);
        assert!(migrated.list_proposals("ghost_note", None).unwrap().is_empty());
        assert!(proposals_has_cascade_fk(&migrated.connect().unwrap()).unwrap());
    }

    #[test]
    fn dismiss_proposal_refuses_accepted_and_preserves_status() {
        let dir = TempDir::new().unwrap();
        let store = VaultStore::open(dir.path()).unwrap();
        let note = store
            .create_note(Some("# Guard Note\n\nInitial.".into()), None, true)
            .unwrap();

        let p_acc = store
            .add_proposal(&note.id, "Antigravity", ProposalKind::Insight, "Accepted insight")
            .unwrap();
        let _ = store.accept_proposal(&p_acc.id).unwrap();

        // Dismissing an already-accepted proposal MUST fail and leave status = accepted
        let err = store.dismiss_proposal(&p_acc.id);
        assert!(matches!(err, Err(VaultError::InvalidProposal(_))));
        let accepted = store
            .list_proposals(&note.id, Some(ProposalStatus::Accepted))
            .unwrap();
        assert_eq!(accepted.len(), 1);
        assert_eq!(accepted[0].id, p_acc.id);
        assert!(store
            .list_proposals(&note.id, Some(ProposalStatus::Dismissed))
            .unwrap()
            .is_empty());

        // Pending proposal dismisses cleanly and repeated dismiss is safely idempotent
        let p_dis = store
            .add_proposal(&note.id, "Antigravity", ProposalKind::Task, "Dismiss me")
            .unwrap();
        store.dismiss_proposal(&p_dis.id).unwrap();
        store.dismiss_proposal(&p_dis.id).unwrap();
        let dismissed = store
            .list_proposals(&note.id, Some(ProposalStatus::Dismissed))
            .unwrap();
        assert_eq!(dismissed.len(), 1);
        assert_eq!(dismissed[0].id, p_dis.id);

        // Unknown proposal ID returns ProposalNotFound
        assert!(matches!(
            store.dismiss_proposal("does-not-exist"),
            Err(VaultError::ProposalNotFound(_))
        ));
    }

    #[test]
    fn wall5_add_proposal_checks_live_inside_immediate_tx() {
        let dir = TempDir::new().unwrap();
        let store = VaultStore::open(dir.path()).unwrap();

        // 1. Private note rejected directly inside add_proposal
        let priv_note = store
            .create_note(Some("# Private\n\nSecret.".into()), None, false)
            .unwrap();
        assert!(matches!(
            store.add_proposal(&priv_note.id, "Agent", ProposalKind::Insight, "Nope"),
            Err(VaultError::NoteNotLive(_))
        ));
        assert!(store.list_proposals(&priv_note.id, None).unwrap().is_empty());

        // 2. Expired live_until rejected; active live_until accepted
        let eph = store
            .create_note(Some("# Ephemeral\n\nBody.".into()), None, false)
            .unwrap();
        store
            .update_note(
                &eph.id,
                UpdateNotePatch {
                    live: Some(false),
                    live_until: Some(Some((Utc::now() - ChronoDuration::minutes(2)).to_rfc3339())),
                    ..Default::default()
                },
            )
            .unwrap();
        assert!(matches!(
            store.add_proposal(&eph.id, "Agent", ProposalKind::Insight, "Expired"),
            Err(VaultError::NoteNotLive(_))
        ));
        store
            .update_note(
                &eph.id,
                UpdateNotePatch {
                    live: Some(false),
                    live_until: Some(Some((Utc::now() + ChronoDuration::minutes(10)).to_rfc3339())),
                    ..Default::default()
                },
            )
            .unwrap();
        store
            .add_proposal(&eph.id, "Agent", ProposalKind::Insight, "Allowed ephemeral")
            .unwrap();

        // 3. External on-disk flip to live: false (without sync_from_disk!) caught inside Immediate tx
        let live_note = store
            .create_note(Some("# Flip Target\n\nInitial live.".into()), None, true)
            .unwrap();
        let note_path = store.note_path(&live_note.id).unwrap();
        let flipped_md = format!(
            "---\nid: {}\nlive: false\npinned: false\ncreated: \"{}\"\nupdated: \"{}\"\n---\n\n# Flip Target\n\nNow private on disk.\n",
            live_note.id, live_note.created, live_note.updated
        );
        fs::write(&note_path, flipped_md).unwrap();
        assert!(matches!(
            store.add_proposal(&live_note.id, "Agent", ProposalKind::Insight, "TOCTOU"),
            Err(VaultError::NoteNotLive(_))
        ));
        assert!(store.list_proposals(&live_note.id, None).unwrap().is_empty());
    }

    #[test]
    fn concurrent_update_note_and_accept_proposal_never_clobber_each_other() {
        let dir = TempDir::new().unwrap();
        let store = Arc::new(VaultStore::open(dir.path()).unwrap());

        for iter in 0..10 {
            let note = store
                .create_note(
                    Some(format!("# Concurrency Note {iter}\n\nBase paragraph.")),
                    Some("ws-old".into()),
                    true,
                )
                .unwrap();
            let token = format!("ACCEPTED_WHISPER_TOKEN_{iter}");
            let prop = store
                .add_proposal(&note.id, "Antigravity", ProposalKind::Insight, &token)
                .unwrap();

            let barrier = Arc::new(Barrier::new(2));
            let s1 = Arc::clone(&store);
            let b1 = Arc::clone(&barrier);
            let pid = prop.id.clone();
            let h1 = std::thread::spawn(move || {
                b1.wait();
                s1.accept_proposal(&pid).unwrap();
            });

            let s2 = Arc::clone(&store);
            let b2 = Arc::clone(&barrier);
            let nid = note.id.clone();
            let h2 = std::thread::spawn(move || {
                b2.wait();
                s2.update_note(
                    &nid,
                    UpdateNotePatch {
                        pinned: Some(true),
                        workspace: Some(Some("ws-new".into())),
                        ..Default::default()
                    },
                )
                .unwrap();
            });

            h1.join().unwrap();
            h2.join().unwrap();

            let final_note = store.get_note(&note.id).unwrap();
            assert!(
                final_note.body.contains(&token),
                "iter {iter}: accepted proposal prose was clobbered by concurrent update_note!"
            );
            assert!(
                final_note.pinned,
                "iter {iter}: pinned metadata was clobbered by concurrent accept_proposal!"
            );
            assert_eq!(
                final_note.workspace.as_deref(),
                Some("ws-new"),
                "iter {iter}: workspace metadata was clobbered by concurrent accept_proposal!"
            );
        }
    }

    #[test]
    fn atomic_proposal_stamp_writes_cleanly_under_concurrency() {
        let dir = TempDir::new().unwrap();
        let store = Arc::new(VaultStore::open(dir.path()).unwrap());
        let barrier = Arc::new(Barrier::new(6));
        let mut handles = Vec::new();
        for _ in 0..6 {
            let s = Arc::clone(&store);
            let b = Arc::clone(&barrier);
            handles.push(std::thread::spawn(move || {
                b.wait();
                for _ in 0..10 {
                    s.touch_proposal_stamp().unwrap();
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }

        let stamp_contents = fs::read_to_string(dir.path().join(STAMP_FILE_NAME)).unwrap();
        assert!(
            stamp_contents.trim().parse::<i64>().is_ok(),
            "stamp must contain a complete nanosecond integer, got: {stamp_contents:?}"
        );

        let leftover_temps: Vec<String> = fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|name| name.ends_with(".tmp") || name.ends_with(".bak"))
            .collect();
        assert!(
            leftover_temps.is_empty(),
            "atomic stamp updates must not leak temp/bak files: {leftover_temps:?}"
        );
    }

    #[test]
    fn whisper_hygiene_normalized_dedup_7d_dismiss_cooldown_14d_ttl_and_cap() {
        let dir = TempDir::new().unwrap();
        let store = VaultStore::open(dir.path()).unwrap();
        let note = store
            .create_note(Some("# Hygiene Hub\n\nBody.".into()), Some("Research".into()), true)
            .unwrap();

        // 1. Normalized dedup (case + whitespace collapse)
        let p1 = store
            .add_proposal(&note.id, "Agent A", ProposalKind::Insight, "Check   Leech\n\tN=17")
            .unwrap();
        let p1_dup = store
            .add_proposal(&note.id, "Agent B", ProposalKind::Insight, "  check leech n=17 ")
            .unwrap();
        assert_eq!(p1.id, p1_dup.id);
        assert_eq!(p1_dup.status, ProposalStatus::Pending);

        // 2. 7-day dismissal cooldown suppresses re-proposing equivalent whisper
        store.dismiss_proposal(&p1.id).unwrap();
        let suppressed = store
            .add_proposal(&note.id, "Agent C", ProposalKind::Insight, "CHECK   LEECH N=17")
            .unwrap();
        assert_eq!(suppressed.id, p1.id);
        assert_eq!(suppressed.status, ProposalStatus::Dismissed);
        assert!(
            store
                .list_proposals(&note.id, Some(ProposalStatus::Pending))
                .unwrap()
                .is_empty(),
            "dismissed whisper must stay suppressed within 7-day cooldown"
        );

        // 3. After cooldown elapses (> 7 days), re-proposing succeeds with a fresh Pending row
        let old_dismiss = (Utc::now() - chrono::Duration::days(PROPOSAL_DISMISS_COOLDOWN_DAYS + 1))
            .to_rfc3339();
        {
            let conn = store.connect().unwrap();
            conn.execute(
                "UPDATE proposals SET dismissed_at = ?1 WHERE id = ?2",
                params![old_dismiss, p1.id],
            )
            .unwrap();
        }
        let reproposed = store
            .add_proposal(&note.id, "Agent D", ProposalKind::Insight, "Check Leech N=17")
            .unwrap();
        assert_ne!(reproposed.id, p1.id);
        assert_eq!(reproposed.status, ProposalStatus::Pending);

        // 4. 14-day pending TTL auto-expires stale pending proposals on subsequent add_proposal
        let stale_created =
            (Utc::now() - chrono::Duration::days(PROPOSAL_PENDING_TTL_DAYS + 2)).to_rfc3339();
        {
            let conn = store.connect().unwrap();
            conn.execute(
                "UPDATE proposals SET created = ?1 WHERE id = ?2",
                params![stale_created, reproposed.id],
            )
            .unwrap();
        }
        let fresh = store
            .add_proposal(&note.id, "Agent E", ProposalKind::Task, "Fresh distinct task")
            .unwrap();
        assert_eq!(fresh.status, ProposalStatus::Pending);
        let pending_after_ttl = store
            .list_proposals(&note.id, Some(ProposalStatus::Pending))
            .unwrap();
        assert_eq!(pending_after_ttl.len(), 1);
        assert_eq!(pending_after_ttl[0].id, fresh.id);

        // 5. Per-note pending cap (MAX_PENDING_PROPOSALS_PER_NOTE) auto-expires oldest excess
        for i in 0..(MAX_PENDING_PROPOSALS_PER_NOTE + 5) {
            store
                .add_proposal(
                    &note.id,
                    "Agent Batch",
                    ProposalKind::Insight,
                    &format!("Distinct batch insight #{i}"),
                )
                .unwrap();
        }
        let capped_pending = store
            .list_proposals(&note.id, Some(ProposalStatus::Pending))
            .unwrap();
        assert_eq!(capped_pending.len(), MAX_PENDING_PROPOSALS_PER_NOTE);
    }

    #[test]
    fn load_live_snapshot_single_pass_filters_private_and_joins_proposals() {
        let dir = TempDir::new().unwrap();
        let store = VaultStore::open(dir.path()).unwrap();
        let live_a = store
            .create_note(
                Some("# Alpha Quantum Lattice\n\nBody A.".into()),
                Some("Research".into()),
                true,
            )
            .unwrap();
        let live_b = store
            .create_note(
                Some("# Beta Systems\n\nBody B.".into()),
                Some("Engram".into()),
                true,
            )
            .unwrap();
        let priv_n = store
            .create_note(
                Some("# Private Alpha\n\nSECRET_999".into()),
                Some("Research".into()),
                false,
            )
            .unwrap();
        store
            .add_proposal(&live_a.id, "Radar", ProposalKind::Insight, "Alpha whisper")
            .unwrap();

        let snap = store
            .load_live_snapshot(Some(&live_a.id), Some("Research"), Some("Alpha"), 50)
            .unwrap();
        assert_eq!(snap.live_notes.len(), 2);
        assert_eq!(snap.explicit_note.as_ref().map(|n| n.id.as_str()), Some(live_a.id.as_str()));
        assert_eq!(snap.proposals_by_note.get(&live_a.id).map(Vec::len), Some(1));
        assert!(!snap.proposals_by_note.contains_key(&live_b.id));
        assert!(!snap.proposals_by_note.contains_key(&priv_n.id));
        let hits = snap.search_hits.unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, live_a.id);

        // Explicitly requesting private or nonexistent note fails uniformly with NoteNotLive
        assert!(matches!(
            store.load_live_snapshot(Some(&priv_n.id), None, None, 50),
            Err(VaultError::NoteNotLive(_))
        ));
        assert!(matches!(
            store.load_live_snapshot(Some("does-not-exist"), None, None, 50),
            Err(VaultError::NoteNotLive(_))
        ));
    }

    #[test]
    fn expired_and_evicted_separate_from_user_dismissed_and_never_trigger_cooldown() {
        let dir = TempDir::new().unwrap();
        let store = VaultStore::open(dir.path()).unwrap();
        let note = store
            .create_note(Some("# Lifecycle Note\n\nBody.".into()), Some("Research".into()), true)
            .unwrap();

        // 1. TTL auto-expiration transitions to 'expired' (NOT 'dismissed') and does NOT trigger 7d cooldown.
        let p_ttl = store
            .add_proposal(
                &note.id,
                "Radar",
                ProposalKind::Insight,
                "Check sphere bound [ref:ttl_tag_1]",
            )
            .unwrap();
        let stale_created =
            (Utc::now() - chrono::Duration::days(PROPOSAL_PENDING_TTL_DAYS + 2)).to_rfc3339();
        {
            let conn = store.connect().unwrap();
            conn.execute(
                "UPDATE proposals SET created = ?1 WHERE id = ?2",
                params![stale_created, p_ttl.id],
            )
            .unwrap();
        }
        // Adding an unrelated proposal triggers TTL sweep on p_ttl.
        let _trigger = store
            .add_proposal(&note.id, "Radar", ProposalKind::Task, "Trigger TTL sweep")
            .unwrap();
        assert_eq!(
            store.proposal_raw_status(&p_ttl.id).unwrap().as_deref(),
            Some("expired"),
            "TTL-aged proposal must transition to 'expired', not 'dismissed'"
        );
        assert!(
            store
                .list_proposals(&note.id, Some(ProposalStatus::Dismissed))
                .unwrap()
                .is_empty(),
            "expired proposal must never masquerade as user-dismissed"
        );
        // Re-proposing the exact same content immediately MUST succeed (no 7-day dismissal cooldown!).
        let p_ttl_re = store
            .add_proposal(
                &note.id,
                "Radar",
                ProposalKind::Insight,
                "Check sphere bound [ref:ttl_tag_1]",
            )
            .unwrap();
        assert_ne!(p_ttl_re.id, p_ttl.id);
        assert_eq!(p_ttl_re.status, ProposalStatus::Pending);

        // 2. Per-note cap eviction transitions oldest excess to 'evicted' (NOT 'dismissed')
        //    and does NOT trigger 7-day dismissal cooldown.
        let note2 = store
            .create_note(Some("# Cap Note\n\nBody.".into()), Some("Research".into()), true)
            .unwrap();
        let first_evicted = store
            .add_proposal(
                &note2.id,
                "Radar",
                ProposalKind::Insight,
                "Oldest cap candidate [ref:evict_tag_1]",
            )
            .unwrap();
        // Force an earlier created timestamp on first_evicted so ORDER BY created DESC deterministically evicts it.
        {
            let conn = store.connect().unwrap();
            let older = (Utc::now() - chrono::Duration::hours(2)).to_rfc3339();
            conn.execute(
                "UPDATE proposals SET created = ?1 WHERE id = ?2",
                params![older, first_evicted.id],
            )
            .unwrap();
        }
        for i in 0..MAX_PENDING_PROPOSALS_PER_NOTE {
            store
                .add_proposal(
                    &note2.id,
                    "Radar",
                    ProposalKind::Insight,
                    &format!("Newer cap item #{i}"),
                )
                .unwrap();
        }
        assert_eq!(
            store.proposal_raw_status(&first_evicted.id).unwrap().as_deref(),
            Some("evicted"),
            "cap-overflow proposal must transition to 'evicted', not 'dismissed'"
        );
        assert!(
            store
                .list_proposals(&note2.id, Some(ProposalStatus::Dismissed))
                .unwrap()
                .is_empty(),
            "evicted proposal must never masquerade as user-dismissed"
        );
        // Re-proposing the evicted proposal's content immediately MUST succeed with a fresh Pending row.
        let p_evict_re = store
            .add_proposal(
                &note2.id,
                "Radar",
                ProposalKind::Insight,
                "Oldest cap candidate [ref:evict_tag_1]",
            )
            .unwrap();
        assert_ne!(p_evict_re.id, first_evicted.id);
        assert_eq!(p_evict_re.status, ProposalStatus::Pending);

        // 3. Explicit user dismissal STILL sets 'dismissed' and STILL enforces the 7-day cooldown.
        let p_user = store
            .add_proposal(&note.id, "Radar", ProposalKind::Insight, "User rejected whisper")
            .unwrap();
        store.dismiss_proposal(&p_user.id).unwrap();
        assert_eq!(
            store.proposal_raw_status(&p_user.id).unwrap().as_deref(),
            Some("dismissed")
        );
        let suppressed = store
            .add_proposal(&note.id, "Radar", ProposalKind::Insight, "user rejected whisper")
            .unwrap();
        assert_eq!(suppressed.id, p_user.id);
        assert_eq!(suppressed.status, ProposalStatus::Dismissed);
    }

    #[test]
    fn lookup_live_ref_tag_statuses_readonly_zero_writes_and_wall5() {
        let dir = TempDir::new().unwrap();
        let store = VaultStore::open(dir.path()).unwrap();

        let live = store
            .create_note(Some("# Live Hub\n\nBody.".into()), Some("Research".into()), true)
            .unwrap();
        let priv_note = store
            .create_note(Some("# Secret Diary\n\nTOP_SECRET".into()), Some("Private".into()), true)
            .unwrap();
        let toctou_note = store
            .create_note(Some("# TOCTOU Flip\n\nSECRET_FLIP".into()), Some("Private".into()), true)
            .unwrap();

        let p_pend = store
            .add_proposal(&live.id, "Radar", ProposalKind::Insight, "Pending item [ref:tag_pend]")
            .unwrap();
        let p_acc = store
            .add_proposal(&live.id, "Radar", ProposalKind::Insight, "Accepted item [ref:tag_acc]")
            .unwrap();
        store.accept_proposal(&p_acc.id).unwrap();

        let p_dis = store
            .add_proposal(&live.id, "Radar", ProposalKind::Insight, "Dismissed item [ref:tag_dis]")
            .unwrap();
        store.dismiss_proposal(&p_dis.id).unwrap();

        let p_exp = store
            .add_proposal(&live.id, "Radar", ProposalKind::Insight, "Expired item [ref:tag_exp]")
            .unwrap();
        {
            let conn = store.connect().unwrap();
            let old = (Utc::now() - chrono::Duration::days(PROPOSAL_PENDING_TTL_DAYS + 3)).to_rfc3339();
            conn.execute("UPDATE proposals SET created = ?1 WHERE id = ?2", params![old, p_exp.id])
                .unwrap();
        }
        // Trigger expiration of p_exp via another proposal on live.
        let p_evict_cand = store
            .add_proposal(&live.id, "Radar", ProposalKind::Insight, "Evicted item [ref:tag_evict]")
            .unwrap();
        {
            let conn = store.connect().unwrap();
            let older = (Utc::now() - chrono::Duration::hours(3)).to_rfc3339();
            conn.execute(
                "UPDATE proposals SET created = ?1 WHERE id = ?2",
                params![older, p_evict_cand.id],
            )
            .unwrap();
        }
        // Fill cap to evict p_evict_cand (keeping p_pend fresh).
        for i in 0..MAX_PENDING_PROPOSALS_PER_NOTE {
            store
                .add_proposal(&live.id, "Radar", ProposalKind::Task, &format!("Cap filler {i}"))
                .unwrap();
        }
        // Re-assert p_pend? No, p_pend might have been evicted if older than fillers! Let's add a fresh pending after cap.
        let p_pend_fresh = store
            .add_proposal(&live.id, "Radar", ProposalKind::Insight, "Fresh pending [ref:tag_pend_2]")
            .unwrap();
        let _ = p_pend;

        // Attach proposals to priv_note and toctou_note while Live, then turn BOTH Private!
        store
            .add_proposal(&priv_note.id, "Radar", ProposalKind::Insight, "Secret [ref:tag_priv]")
            .unwrap();
        store
            .update_note(
                &priv_note.id,
                UpdateNotePatch {
                    live: Some(false),
                    ..Default::default()
                },
            )
            .unwrap();

        store
            .add_proposal(&toctou_note.id, "Radar", ProposalKind::Insight, "TOCTOU [ref:tag_toctou]")
            .unwrap();
        // Flip toctou_note to live: false directly on disk WITHOUT syncing SQLite!
        let toctou_path = store.note_path(&toctou_note.id).unwrap();
        let flipped_md = format!(
            "---\nid: {}\nlive: false\npinned: false\ncreated: \"{}\"\nupdated: \"{}\"\n---\n\n# TOCTOU Flip\n\nSECRET_FLIP\n",
            toctou_note.id, toctou_note.created, toctou_note.updated
        );
        fs::write(&toctou_path, flipped_md).unwrap();

        // Snapshot DB header change counter + WAL bytes BEFORE read-only lookup.
        let db_path = dir.path().join(INDEX_DB_NAME);
        let wal_path = dir.path().join(format!("{INDEX_DB_NAME}-wal"));
        let before_header = fs::read(&db_path).unwrap();
        let before_change_counter = before_header[24..28].to_vec();
        let before_wal = fs::read(&wal_path).unwrap_or_default();

        let ro = VaultStore::open_readonly(dir.path());
        let tags: Vec<String> = vec![
            "tag_pend_2".into(),
            "tag_acc".into(),
            "tag_dis".into(),
            "tag_exp".into(),
            "tag_evict".into(),
            "tag_priv".into(),
            "tag_toctou".into(),
            "tag_missing_404".into(),
        ];
        let map = ro.lookup_live_ref_tag_statuses(&tags).unwrap();

        assert_eq!(map["tag_pend_2"].status, "pending");
        assert_eq!(map["tag_pend_2"].proposal_id.as_deref(), Some(p_pend_fresh.id.as_str()));
        assert!(map["tag_pend_2"].updated_at.is_some());

        assert_eq!(map["tag_acc"].status, "accepted");
        assert_eq!(map["tag_acc"].proposal_id.as_deref(), Some(p_acc.id.as_str()));
        assert!(map["tag_acc"].updated_at.is_some());

        assert_eq!(map["tag_dis"].status, "dismissed");
        assert_eq!(map["tag_dis"].proposal_id.as_deref(), Some(p_dis.id.as_str()));
        assert!(map["tag_dis"].updated_at.is_some());

        assert_eq!(map["tag_exp"].status, "expired");
        assert_eq!(map["tag_exp"].proposal_id.as_deref(), Some(p_exp.id.as_str()));
        assert!(map["tag_exp"].updated_at.is_some());

        assert_eq!(map["tag_evict"].status, "evicted");
        assert_eq!(map["tag_evict"].proposal_id.as_deref(), Some(p_evict_cand.id.as_str()));
        assert!(map["tag_evict"].updated_at.is_some());

        // Wall-5 negative controls: Private note & disk-flipped TOCTOU Private note MUST match missing tag identically!
        assert_eq!(map["tag_priv"], map["tag_missing_404"]);
        assert_eq!(map["tag_toctou"], map["tag_missing_404"]);
        assert_eq!(map["tag_missing_404"].status, "not_found");
        assert!(map["tag_missing_404"].proposal_id.is_none());
        assert!(map["tag_missing_404"].updated_at.is_none());

        // Zero DB writes check
        let after_header = fs::read(&db_path).unwrap();
        let after_wal = fs::read(&wal_path).unwrap_or_default();
        assert_eq!(
            before_change_counter,
            &after_header[24..28],
            "read-only ref-tag status lookup must not advance SQLite change counter"
        );
        assert_eq!(
            before_wal, after_wal,
            "read-only ref-tag status lookup must not write to SQLite WAL"
        );
    }

    #[test]
    fn engram_b1_ntfs_case_mismatch_frontmatter_id_oracle_and_phantom_rows() {
        let dir = TempDir::new().unwrap();
        let store = VaultStore::open(dir.path()).unwrap();

        fs::write(
            dir.path().join("SecretRoadmap.md"),
            "---\nid: SecretRoadmap\nlive: false\n---\n\n# Secret Roadmap\n\nTOP_SECRET_ROADMAP\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("NoIdLive.md"),
            "---\nlive: true\n---\n\n# NoId Live Note\n\nVisible body content.\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("CopiedSecret.md"),
            "---\nid: OriginalSecretId\nlive: false\n---\n\n# Copied Secret\n\nSECRET_COPY\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("CopiedLive.md"),
            "---\nid: OriginalLiveId\nlive: true\n---\n\n# Copied Live\n\nLIVE_COPY\n",
        )
        .unwrap();

        store.sync_from_disk().unwrap();

        let query_ids = |table: &str| -> Vec<String> {
            let conn = store.connect().unwrap();
            let mut stmt = conn
                .prepare(&format!("SELECT id FROM {table} ORDER BY id ASC"))
                .unwrap();
            stmt.query_map([], |r| r.get::<_, String>(0))
                .unwrap()
                .map(|r| r.unwrap())
                .collect()
        };

        let expected_ids = vec!["NoIdLive".to_string(), "SecretRoadmap".to_string()];
        assert_eq!(query_ids("notes"), expected_ids);
        assert_eq!(query_ids("notes_fts"), expected_ids);

        // Snapshot DB change counter + WAL bytes BEFORE adversarial queries.
        let db_path = dir.path().join(INDEX_DB_NAME);
        let wal_path = dir.path().join(format!("{INDEX_DB_NAME}-wal"));
        let before_cc = fs::read(&db_path).unwrap()[24..28].to_vec();
        let before_wal = fs::read(&wal_path).unwrap_or_default();

        // 1. Case-mismatched private note ("secretroadmap") -> NoteNotFound, zero leak, zero SQLite mutation.
        let err_sr = store.get_note("secretroadmap").unwrap_err();
        assert!(matches!(err_sr, VaultError::NoteNotFound(_)));
        assert!(!err_sr.to_string().contains("SecretRoadmap"));
        assert!(matches!(
            store.add_proposal("secretroadmap", "Agent", ProposalKind::Insight, "Probe"),
            Err(VaultError::NoteNotFound(_))
        ));
        assert!(matches!(
            store.update_note(
                "secretroadmap",
                UpdateNotePatch {
                    live: Some(true),
                    ..Default::default()
                }
            ),
            Err(VaultError::NoteNotFound(_))
        ));

        // 2. Case-mismatched omitted-id Live note ("noidlive") -> NoteNotFound, ZERO phantom row pollution.
        let err_nl = store.get_note("noidlive").unwrap_err();
        assert!(matches!(err_nl, VaultError::NoteNotFound(_)));
        assert!(matches!(
            store.add_proposal("noidlive", "Agent", ProposalKind::Insight, "Phantom"),
            Err(VaultError::NoteNotFound(_))
        ));

        // 3. Mismatched frontmatter ID on Private note ("CopiedSecret") -> NoteNotLive, zero meta.id leak, zero SQLite mutation.
        let err_cs = store.get_note("CopiedSecret").unwrap_err();
        assert!(matches!(err_cs, VaultError::NoteNotLive(_)));
        assert!(
            !err_cs.to_string().contains("OriginalSecretId"),
            "error leaked frontmatter meta.id: {err_cs}"
        );
        let err_cs_prop = store
            .add_proposal("CopiedSecret", "Agent", ProposalKind::Insight, "Probe")
            .unwrap_err();
        assert!(matches!(err_cs_prop, VaultError::NoteNotLive(_)));
        assert!(!err_cs_prop.to_string().contains("OriginalSecretId"));

        // 4. Mismatched frontmatter ID on Live note ("CopiedLive") -> InvalidId, never leaks meta.id.
        let err_cl = store.get_note("CopiedLive").unwrap_err();
        assert!(matches!(err_cl, VaultError::InvalidId(_)));
        assert!(
            !err_cl.to_string().contains("OriginalLiveId"),
            "error leaked frontmatter meta.id: {err_cl}"
        );

        // Verify ZERO SQLite mutations & ZERO phantom rows in notes / notes_fts.
        let after_cc = fs::read(&db_path).unwrap()[24..28].to_vec();
        let after_wal = fs::read(&wal_path).unwrap_or_default();
        assert_eq!(
            before_cc, after_cc,
            "case-mismatched / mismatched-frontmatter probes must not write to .index.db"
        );
        assert_eq!(
            before_wal, after_wal,
            "case-mismatched / mismatched-frontmatter probes must not write to .index.db-wal"
        );
        assert_eq!(query_ids("notes"), expected_ids);
        assert_eq!(query_ids("notes_fts"), expected_ids);

        // 5. Hard-negative: exact-case Live note works, path-traversal IDs rejected, case-mismatched delete preserves file.
        let valid = store.get_note("NoIdLive").unwrap();
        assert_eq!(valid.id, "NoIdLive");
        assert!(valid.is_live_now());
        let prop = store
            .add_proposal("NoIdLive", "Agent", ProposalKind::Insight, "Valid exact-case")
            .unwrap();
        assert_eq!(prop.note_id, "NoIdLive");

        for bad_id in ["../evil", "", "sub/note", "bad id"] {
            assert!(
                matches!(store.get_note(bad_id), Err(VaultError::InvalidId(_))),
                "syntactically invalid ID {bad_id:?} must be rejected"
            );
            assert!(
                matches!(
                    store.add_proposal(bad_id, "Agent", ProposalKind::Insight, "Nope"),
                    Err(VaultError::InvalidId(_))
                ),
                "syntactically invalid ID {bad_id:?} must be rejected in add_proposal"
            );
        }

        // Case-mismatched delete_note must NOT unlink SecretRoadmap.md on NTFS.
        store.delete_note("secretroadmap").unwrap();
        assert!(
            dir.path().join("SecretRoadmap.md").is_file(),
            "case-mismatched delete_note must never delete SecretRoadmap.md"
        );
    }

    #[test]
    fn engram_b3_lookup_live_ref_tag_statuses_legacy_v1_and_v2_live_until_hard_negative() {
        // 1. Legacy v1 .index.db without live_until / live_until_us / updated_at / dismissed_at columns.
        let v1_dir = TempDir::new().unwrap();
        let v1_db = v1_dir.path().join(INDEX_DB_NAME);
        fs::write(
            v1_dir.path().join("v1_live.md"),
            "---\nid: v1_live\nlive: true\n---\n\n# V1 Live\n\nBody.\n",
        )
        .unwrap();
        fs::write(
            v1_dir.path().join("v1_priv.md"),
            "---\nid: v1_priv\nlive: false\n---\n\n# V1 Private\n\nSecret.\n",
        )
        .unwrap();
        {
            let conn = Connection::open(&v1_db).unwrap();
            conn.execute_batch(
                "
                CREATE TABLE notes (
                    id TEXT PRIMARY KEY,
                    title TEXT NOT NULL,
                    preview TEXT NOT NULL,
                    body TEXT NOT NULL,
                    live INTEGER NOT NULL DEFAULT 1,
                    workspace TEXT,
                    pinned INTEGER NOT NULL DEFAULT 0,
                    created TEXT NOT NULL,
                    updated TEXT NOT NULL,
                    file_path TEXT NOT NULL
                );
                CREATE VIRTUAL TABLE notes_fts USING fts5(
                    id UNINDEXED, title, body, workspace, tokenize = 'unicode61'
                );
                CREATE TABLE proposals (
                    id TEXT PRIMARY KEY,
                    note_id TEXT NOT NULL,
                    source TEXT NOT NULL,
                    kind TEXT NOT NULL DEFAULT 'insight',
                    content TEXT NOT NULL,
                    status TEXT NOT NULL DEFAULT 'pending',
                    created TEXT NOT NULL
                );
                INSERT INTO notes (id, title, preview, body, live, workspace, pinned, created, updated, file_path)
                VALUES
                    ('v1_live', 'V1 Live', 'Body.', '# V1 Live\n\nBody.\n', 1, 'Research', 0, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', 'v1_live.md'),
                    ('v1_priv', 'V1 Private', 'Secret.', '# V1 Private\n\nSecret.\n', 0, 'Private', 0, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', 'v1_priv.md');
                INSERT INTO proposals (id, note_id, source, kind, content, status, created)
                VALUES
                    ('p_v1_live', 'v1_live', 'Radar', 'insight', 'Legacy item [ref:v1_ok]', 'pending', '2026-01-02T00:00:00Z'),
                    ('p_v1_priv', 'v1_priv', 'Radar', 'insight', 'Private item [ref:v1_secret]', 'pending', '2026-01-02T00:00:00Z');
                ",
            )
            .unwrap();
        }

        let before_cc = fs::read(&v1_db).unwrap()[24..28].to_vec();
        let ro_v1 = VaultStore::open_readonly(v1_dir.path());
        let v1_map = ro_v1
            .lookup_live_ref_tag_statuses(&[
                "v1_ok".into(),
                "v1_secret".into(),
                "v1_missing".into(),
            ])
            .unwrap();
        assert_eq!(v1_map["v1_ok"].status, "pending");
        assert_eq!(v1_map["v1_ok"].proposal_id.as_deref(), Some("p_v1_live"));
        assert_eq!(
            v1_map["v1_ok"].updated_at.as_deref(),
            Some("2026-01-02T00:00:00Z")
        );
        assert_eq!(v1_map["v1_secret"], v1_map["v1_missing"]);
        assert_eq!(v1_map["v1_missing"].status, "not_found");
        let after_cc = fs::read(&v1_db).unwrap()[24..28].to_vec();
        assert_eq!(
            before_cc, after_cc,
            "legacy v1 read-only ref-tag lookup must perform 0 DB writes"
        );

        // 2. Hard-negative on v2 .index.db: live_until_us > now STILL works for active ephemeral
        //    notes and STILL rejects expired ephemeral notes.
        let v2_dir = TempDir::new().unwrap();
        let v2_store = VaultStore::open(v2_dir.path()).unwrap();

        let active_eph = v2_store
            .create_note(Some("# Active Eph\n\nBody.".into()), None, false)
            .unwrap();
        v2_store
            .update_note(
                &active_eph.id,
                UpdateNotePatch {
                    live: Some(false),
                    live_until: Some(Some((Utc::now() + ChronoDuration::minutes(20)).to_rfc3339())),
                    ..Default::default()
                },
            )
            .unwrap();
        let p_active = v2_store
            .add_proposal(
                &active_eph.id,
                "Radar",
                ProposalKind::Insight,
                "Active ephemeral [ref:v2_eph_active]",
            )
            .unwrap();

        let expired_eph = v2_store
            .create_note(Some("# Expired Eph\n\nBody.".into()), None, true)
            .unwrap();
        v2_store
            .add_proposal(
                &expired_eph.id,
                "Radar",
                ProposalKind::Insight,
                "Expired ephemeral [ref:v2_eph_expired]",
            )
            .unwrap();
        v2_store
            .update_note(
                &expired_eph.id,
                UpdateNotePatch {
                    live: Some(false),
                    live_until: Some(Some((Utc::now() - ChronoDuration::minutes(5)).to_rfc3339())),
                    ..Default::default()
                },
            )
            .unwrap();

        let ro_v2 = VaultStore::open_readonly(v2_dir.path());
        let v2_map = ro_v2
            .lookup_live_ref_tag_statuses(&[
                "v2_eph_active".into(),
                "v2_eph_expired".into(),
                "v2_missing".into(),
            ])
            .unwrap();
        assert_eq!(v2_map["v2_eph_active"].status, "pending");
        assert_eq!(
            v2_map["v2_eph_active"].proposal_id.as_deref(),
            Some(p_active.id.as_str())
        );
        assert_eq!(v2_map["v2_eph_expired"], v2_map["v2_missing"]);
        assert_eq!(v2_map["v2_missing"].status, "not_found");
    }

    #[test]
    fn wave9a2_readonly_list_live_zero_writes_and_wall5() {
        let dir = TempDir::new().unwrap();
        // Brand-new vault dir with ONLY .md files and NO .index.db: must perform 0 writes and create 0 DB files.
        fs::write(
            dir.path().join("live-persist.md"),
            "---\nid: live-persist\nlive: true\nworkspace: Research\npinned: true\ncreated: \"2026-12-10T00:00:00Z\"\nupdated: \"2026-12-14T00:00:00Z\"\n---\n\n# Live Persist\n\nVisible content.\n",
        )
        .unwrap();
        let future_until = (Utc::now() + ChronoDuration::hours(2)).to_rfc3339();
        fs::write(
            dir.path().join("live-ephemeral.md"),
            format!(
                "---\nid: live-ephemeral\nlive: false\nlive_until: \"{future_until}\"\nworkspace: General\npinned: false\ncreated: \"2026-12-10T00:00:00Z\"\nupdated: \"2026-12-14T01:00:00Z\"\n---\n\n# Live Ephemeral\n\nEphemeral active.\n"
            ),
        )
        .unwrap();
        fs::write(
            dir.path().join("private-secret.md"),
            "---\nid: private-secret\nlive: false\nworkspace: Research\npinned: true\n---\n\n# Secret\n\nPRIVATE_999\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("expired-secret.md"),
            "---\nid: expired-secret\nlive: false\nlive_until: \"2020-01-01T00:00:00Z\"\nworkspace: Research\n---\n\n# Expired\n\nEXPIRED_888\n",
        )
        .unwrap();

        let missing_dir = dir.path().join("does-not-exist-subdir");
        let ro_missing = VaultStore::open_readonly(&missing_dir);
        assert!(ro_missing.list_live_full_notes_readonly(None).unwrap().is_empty());
        assert!(!missing_dir.exists(), "open_readonly + list_live must never create dirs");

        let ro = VaultStore::open_readonly(dir.path());
        let notes = ro.list_live_full_notes_readonly(None).unwrap();
        let ids: Vec<&str> = notes.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(ids, vec!["live-persist", "live-ephemeral"]);
        assert!(!dir.path().join(INDEX_DB_NAME).exists(), "must not create .index.db");

        let filtered = ro.list_live_full_notes_readonly(Some("research")).unwrap();
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].id, "live-persist");
    }

    #[test]
    fn wave9a2_single_tx_live_note_with_proposals_and_movefileexw_concurrent_reads() {
        let dir = TempDir::new().unwrap();
        let store = VaultStore::open(dir.path()).unwrap();
        let live = store
            .create_note(Some("# Live Snap\n\nInitial body.".into()), Some("Research".into()), true)
            .unwrap();
        let prop = store
            .add_proposal(&live.id, "Mesh", ProposalKind::Insight, "Check invariant [ref:snap_1]")
            .unwrap();

        // 1. Single-tx read returns Live note + proposals atomically
        let (note, props) = store
            .get_live_note_with_proposals(&live.id, Some(ProposalStatus::Pending))
            .unwrap();
        assert_eq!(note.id, live.id);
        assert_eq!(props.len(), 1);
        assert_eq!(props[0].id, prop.id);

        // 2. Flip note to Local directly on disk -> single-tx check immediately rejects (Wall 5)
        let note_path = store.note_path(&live.id).unwrap();
        let flipped_md = format!(
            "---\nid: {}\nlive: false\npinned: false\ncreated: \"{}\"\nupdated: \"{}\"\n---\n\n# Live Snap\n\nNOW_PRIVATE\n",
            live.id, live.created, live.updated
        );
        fs::write(&note_path, flipped_md).unwrap();
        assert!(matches!(
            store.get_live_note_with_proposals(&live.id, None),
            Err(VaultError::NoteNotLive(_))
        ));

        // 3a. MoveFileExW bounded sharing-violation retry (5 x 15ms) succeeds when a transient FILE_SHARE_READ lock clears (~30ms)
        let target = store
            .create_note(Some("# Atomic Target\n\nv0".into()), None, true)
            .unwrap();
        let target_path = store.note_path(&target.id).unwrap();
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            const FILE_SHARE_READ: u32 = 0x1;
            let locked_handle = OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ)
                .open(&target_path)
                .unwrap();
            let releaser = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(30));
                drop(locked_handle);
            });
            store
                .update_note(
                    &target.id,
                    UpdateNotePatch {
                        body: Some("# Atomic Target\n\nAfter transient lock\n".into()),
                        ..Default::default()
                    },
                )
                .unwrap();
            releaser.join().unwrap();
            assert!(store
                .get_note(&target.id)
                .unwrap()
                .body
                .contains("After transient lock"));
        }

        // 3b. MoveFileExW atomic write succeeds with zero missing-file gap under concurrent readers
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stop_r = stop.clone();
        let path_r = target_path.clone();
        let reader = std::thread::spawn(move || {
            let mut reads = 0usize;
            while !stop_r.load(std::sync::atomic::Ordering::Relaxed) {
                match fs::read_to_string(&path_r) {
                    Ok(s) => {
                        assert!(
                            s.contains("# Atomic Target"),
                            "concurrent reader observed torn content: {s}"
                        );
                        reads += 1;
                    }
                    Err(e) => {
                        assert_ne!(
                            e.kind(),
                            std::io::ErrorKind::NotFound,
                            "MoveFileExW must never expose a missing-file gap"
                        );
                    }
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            reads
        });

        let mut write_err = None;
        for i in 1..=25 {
            if let Err(e) = store.update_note(
                &target.id,
                UpdateNotePatch {
                    body: Some(format!("# Atomic Target\n\nRevision v{i}\n")),
                    ..Default::default()
                },
            ) {
                write_err = Some(e);
                break;
            }
        }
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let reads = reader.join().unwrap();
        assert!(write_err.is_none(), "atomic update failed: {write_err:?}");
        assert!(reads > 0, "reader should observe atomic updates");
        let final_note = store.get_note(&target.id).unwrap();
        assert!(final_note.body.contains("Revision v25"));
    }

    #[test]
    fn sync_from_disk_never_clobbers_concurrent_live_off_or_resurrects_deleted_note() {
        let dir = TempDir::new().unwrap();
        let store = VaultStore::open(dir.path()).unwrap();

        let n_toggle = store
            .create_note(Some("# Toggle Race\n\nInitial live body".into()), None, true)
            .unwrap();
        let n_del = store
            .create_note(Some("# Delete Race\n\nSoon deleted".into()), None, true)
            .unwrap();

        // Open second handle BEFORE external edits so `VaultStore::open` doesn't pre-sync them.
        let store_clone = VaultStore::open(dir.path()).unwrap();

        // Simulate external disk edits that force `sync_from_disk` to read both files outside a tx.
        let p_toggle = dir.path().join(format!("{}.md", n_toggle.id));
        let p_del = dir.path().join(format!("{}.md", n_del.id));
        fs::write(
            &p_toggle,
            format!(
                "---\nid: {}\nlive: true\n---\n\n# Toggle Race\n\nExternal pre-race edit (longer)\n",
                n_toggle.id
            ),
        )
        .unwrap();
        fs::write(
            &p_del,
            format!(
                "---\nid: {}\nlive: true\n---\n\n# Delete Race\n\nExternal pre-race edit (longer)\n",
                n_del.id
            ),
        )
        .unwrap();

        let id_toggle = n_toggle.id.clone();
        let id_del = n_del.id.clone();
        let hook_ran = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let hook_ran_c = hook_ran.clone();

        // Pause `sync_from_disk` right after reading both files as `live: true` and before tx commit;
        // concurrently turn `n_toggle` private (`live: false`) and delete `n_del`.
        let mut conn = store.connect().unwrap();
        store
            .sync_from_disk_on_conn_with_hook(&mut conn, move || {
                hook_ran_c.store(true, std::sync::atomic::Ordering::SeqCst);
                store_clone
                    .update_note(
                        &id_toggle,
                        UpdateNotePatch {
                            live: Some(false),
                            ..Default::default()
                        },
                    )
                    .unwrap();
                store_clone.delete_note(&id_del).unwrap();
            })
            .unwrap();
        assert!(
            hook_ran.load(std::sync::atomic::Ordering::SeqCst),
            "concurrency hook must execute during sync_from_disk"
        );

        // 1. `n_toggle` MUST remain private (live = 0) in SQLite and Wall-5 gated!
        let db_live: i64 = conn
            .query_row(
                "SELECT live FROM notes WHERE id = ?1",
                params![&n_toggle.id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(db_live, 0, "stale sync_from_disk must not flip live 0 -> 1");
        assert!(matches!(
            store.get_live_note_with_proposals(&n_toggle.id, None),
            Err(VaultError::NoteNotLive(_))
        ));

        // 2. `n_del` MUST remain deleted in both `notes` and `notes_fts` (no zombie resurrection).
        let del_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM notes WHERE id = ?1",
                params![&n_del.id],
                |r| r.get(0),
            )
            .unwrap();
        let del_fts_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM notes_fts WHERE id = ?1",
                params![&n_del.id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(del_count, 0, "deleted note must not be resurrected in notes");
        assert_eq!(
            del_fts_count, 0,
            "deleted note must not be resurrected in notes_fts"
        );
    }

    #[test]
    fn notes_fts_rowid_aligned_and_handles_scrambled_legacy_rowids() {
        let dir = TempDir::new().unwrap();
        let store = VaultStore::open(dir.path()).unwrap();

        let a = store
            .create_note(Some("# Alpha\n\nFirst token alpha_unique".into()), None, true)
            .unwrap();
        let b = store
            .create_note(Some("# Beta\n\nSecond token beta_unique".into()), None, true)
            .unwrap();

        let conn = store.connect().unwrap();
        let rowid_a: i64 = conn
            .query_row("SELECT rowid FROM notes WHERE id = ?1", params![&a.id], |r| {
                r.get(0)
            })
            .unwrap();
        let fts_rowid_a: i64 = conn
            .query_row(
                "SELECT rowid FROM notes_fts WHERE id = ?1",
                params![&a.id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(rowid_a, fts_rowid_a, "new notes must align notes_fts.rowid == notes.rowid");

        // Scramble legacy `notes_fts` so note B occupies note A's rowid (and vice versa).
        conn.execute("DELETE FROM notes_fts", []).unwrap();
        let rowid_b: i64 = conn
            .query_row("SELECT rowid FROM notes WHERE id = ?1", params![&b.id], |r| {
                r.get(0)
            })
            .unwrap();
        conn.execute(
            "INSERT INTO notes_fts (rowid, id, title, body, workspace) VALUES (?1, ?2, 'Beta', 'beta_unique', '')",
            params![rowid_a, &b.id],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO notes_fts (rowid, id, title, body, workspace) VALUES (?1, ?2, 'Alpha', 'alpha_unique', '')",
            params![rowid_b, &a.id],
        )
        .unwrap();
        drop(conn);

        // Updating A and deleting B must succeed with zero UNIQUE constraint errors and exact FTS parity.
        store
            .update_note(
                &a.id,
                UpdateNotePatch {
                    body: Some("# Alpha\n\nUpdated token gamma_unique".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        store.delete_note(&b.id).unwrap();

        let gamma_hits = store.search_notes("gamma_unique", None, true, 10).unwrap();
        assert_eq!(gamma_hits.len(), 1);
        assert_eq!(gamma_hits[0].id, a.id);
        let beta_hits = store.search_notes("beta_unique", None, true, 10).unwrap();
        assert!(beta_hits.is_empty());
    }

    #[test]
    fn wall5_mismatched_id_non_live_edit_purges_stale_rows_and_stops_write_thrash() {
        let tmp = tempfile::tempdir().unwrap();
        let store = VaultStore::open(tmp.path()).unwrap();

        let created = store
            .create_note(
                Some("# Secret Switch\n\nsensitive_token_wall5_xyz".into()),
                Some("Research".into()),
                true,
            )
            .unwrap();
        assert_eq!(store.list_notes(None, true).unwrap().len(), 1);

        // Externally overwrite the previously-Live file with a mismatched `id` AND `live: false`.
        let note_path = tmp.path().join(format!("{}.md", created.id));
        fs::write(
            &note_path,
            "---\nid: other-mismatched-id\nlive: false\n---\n# Now Private\n\nprivate_secret_body\n",
        )
        .unwrap();

        // First sync must purge the stale Live row + notes_fts entry + proposals.
        let s1 = store.sync_from_disk_stats().unwrap();
        assert_eq!(s1.deleted, 1, "stale previously-Live row must be purged on mismatched non-Live edit");
        assert!(store.list_notes(None, true).unwrap().is_empty());
        assert!(store.search_notes("sensitive_token_wall5_xyz", None, true, 10).unwrap().is_empty());
        assert!(store.search_notes("private_secret_body", None, true, 10).unwrap().is_empty());

        // Second sync must be strictly steady-state (0 write transactions, 0 deletions).
        let s2 = store.sync_from_disk_stats().unwrap();
        assert_eq!(s2.write_tx_count, 0, "must not thrash IMMEDIATE write tx after cleanup");
        assert_eq!(s2.deleted, 0);

        // Hard-negative: direct read on the mismatched non-Live file still returns NoteNotLive
        // without leaking `other-mismatched-id`.
        match store.get_note(&created.id) {
            Err(VaultError::NoteNotLive(reported_id)) => {
                assert_eq!(reported_id, created.id);
                assert!(!reported_id.contains("other-mismatched-id"));
            }
            other => panic!("expected NoteNotLive, got {other:?}"),
        }

        // Regression: search_notes_with_offset with offset > i64::MAX must return empty (never wrap negative).
        let live2 = store
            .create_note(Some("# Offset Probe\n\noffset_probe_token".into()), None, true)
            .unwrap();
        assert_eq!(
            store
                .search_notes_with_offset("offset_probe_token", None, true, 10, 0)
                .unwrap()
                .len(),
            1
        );
        assert!(
            store
                .search_notes_with_offset("offset_probe_token", None, true, 10, usize::MAX)
                .unwrap()
                .is_empty()
        );
        assert!(
            store
                .search_notes_with_offset(
                    "offset_probe_token",
                    None,
                    true,
                    10,
                    (i64::MAX as usize) + 1
                )
                .unwrap()
                .is_empty()
        );
        let _ = live2;
    }

    #[test]
    fn readonly_frontmatter_peek_handles_large_yaml_unclosed_and_parity() {
        let ro_dir = TempDir::new().unwrap();

        // 1. Live note with >10 KiB custom YAML frontmatter (past the 8 KiB peek cap) -> MUST still be returned via full-read fallback.
        let mut huge_yaml = String::from("---\nid: \"live-huge-yaml\"\nlive: true\nworkspace: \"Research\"\ncreated: \"2026-12-15T00:00:00Z\"\nupdated: \"2026-12-15T00:00:00Z\"\ncustom_notes:\n");
        for i in 0..220 {
            huge_yaml.push_str(&format!(
                "  - item_{i:03}_padding_to_exceed_8192_byte_frontmatter_peek_cap\n"
            ));
        }
        assert!(huge_yaml.len() > FRONTMATTER_PEEK_MAX_BYTES + 1024);
        huge_yaml.push_str("---\n\n# Huge YAML Live\n\nBody after >8 KiB frontmatter.\n");
        fs::write(ro_dir.path().join("live-huge-yaml.md"), &huge_yaml).unwrap();

        // 2. Private note with >16 KiB body -> skipped without leakage.
        let priv_body = "secret_private_token ".repeat(1000);
        fs::write(
            ro_dir.path().join("priv-big.md"),
            format!("---\nid: \"priv-big\"\nlive: false\nworkspace: \"Research\"\n---\n\n# Private\n\n{priv_body}\n"),
        )
        .unwrap();

        // 3. Unclosed frontmatter with `live: true` inside and >10 KiB body -> MUST fail closed.
        let unclosed = format!(
            "---\nid: \"unclosed-live\"\nlive: true\nworkspace: \"Research\"\n# no closing fence\n{}\n",
            "padding_line\n".repeat(900)
        );
        fs::write(ro_dir.path().join("unclosed-live.md"), &unclosed).unwrap();

        // 4. Live note with UTF-8 BOM, CRLF endings, and multi-byte UTF-8 straddling byte 1024 and 8192 boundaries.
        let mut utf8_body = String::new();
        while utf8_body.len() < 9500 {
            utf8_body.push_str("héllo-世界-🚀-");
        }
        let bom_crlf = format!(
            "\u{FEFF}---\r\nid: \"live-bom-crlf\"\r\nlive: true\r\nworkspace: \"Research\"\r\n---\r\n\r\n# BOM CRLF Note\r\n\r\n{utf8_body}\r\n"
        );
        fs::write(ro_dir.path().join("live-bom-crlf.md"), &bom_crlf).unwrap();

        // 5. Small (<1 KiB) Live note without explicit created/updated -> fallback_ts populated from metadata.
        fs::write(
            ro_dir.path().join("live-small.md"),
            "---\nid: \"live-small\"\nlive: true\nworkspace: \"Engram\"\n---\n\n# Small Live\n\nTiny.\n",
        )
        .unwrap();

        // 6. Live note with mismatched frontmatter id -> rejected.
        fs::write(
            ro_dir.path().join("mismatch-stem.md"),
            "---\nid: \"different-id\"\nlive: true\nworkspace: \"Research\"\n---\n\n# Mismatch\n",
        )
        .unwrap();

        // 7. Plain Markdown file without frontmatter -> fails closed immediately.
        fs::write(
            ro_dir.path().join("no-frontmatter.md"),
            format!("# No Frontmatter\n\n{}\n", "text ".repeat(2500)),
        )
        .unwrap();

        // 8. Live note whose frontmatter has invalid UTF-8 in the body -> skipped just like fs::read_to_string.
        let mut bad_utf8 = b"---\nid: \"live-bad-utf8\"\nlive: true\nworkspace: \"Research\"\n---\n\n# Bad\n".to_vec();
        bad_utf8.extend(std::iter::repeat_n(b'a', 2000));
        bad_utf8.push(0xFF);
        fs::write(ro_dir.path().join("live-bad-utf8.md"), &bad_utf8).unwrap();

        let ro_store = VaultStore::open_readonly(ro_dir.path());
        let all_live = ro_store.list_live_full_notes_readonly(None).unwrap();
        let mut ids: Vec<&str> = all_live.iter().map(|n| n.id.as_str()).collect();
        ids.sort_unstable();
        assert_eq!(ids, vec!["live-bom-crlf", "live-huge-yaml", "live-small"]);

        let research_live = ro_store
            .list_live_full_notes_readonly(Some("research"))
            .unwrap();
        let mut res_ids: Vec<&str> = research_live.iter().map(|n| n.id.as_str()).collect();
        res_ids.sort_unstable();
        assert_eq!(res_ids, vec!["live-bom-crlf", "live-huge-yaml"]);

        let small = all_live.iter().find(|n| n.id == "live-small").unwrap();
        assert!(!small.created.is_empty());
        assert!(!small.updated.is_empty());

        let bom = all_live.iter().find(|n| n.id == "live-bom-crlf").unwrap();
        assert!(!bom.body.contains('\r'));
        assert!(bom.body.contains("héllo-世界-🚀-"));

        // Zero DB or WAL files created during readonly scan.
        assert!(!ro_dir.path().join(INDEX_DB_NAME).exists());
        assert!(!ro_dir.path().join(".index.db-wal").exists());
    }

    #[test]
    #[ignore = "manual release micro-benchmark for 500-note readonly/sync/frontmatter hot paths"]
    fn bench_readonly_and_sync_500_notes() {
        use std::hint::black_box;
        use std::time::Instant;

        let ro_dir = TempDir::new().unwrap();
        let sync_dir = TempDir::new().unwrap();

        let body_chunk = "## Section\n\nDeterministic benchmark paragraph with markdown syntax, `inline_code`, and - [ ] open task items.\n\n";
        let mut big_body = String::with_capacity(16 * 1024 + 256);
        while big_body.len() < 16 * 1024 {
            big_body.push_str(body_chunk);
        }

        for i in 0..500usize {
            let is_live = i < 10;
            let id = if is_live {
                format!("live-{i:02}")
            } else {
                format!("priv-{i:03}")
            };
            let ws = if i % 2 == 0 { "Research" } else { "Engram" };
            let raw = format!(
                "---\nid: \"{id}\"\nlive: {is_live}\nworkspace: \"{ws}\"\npinned: false\ncreated: \"2026-12-15T00:00:00Z\"\nupdated: \"2026-12-15T00:00:00Z\"\n---\n\n# Note {id}\n\n{big_body}"
            );
            fs::write(ro_dir.path().join(format!("{id}.md")), &raw).unwrap();
            fs::write(sync_dir.path().join(format!("{id}.md")), &raw).unwrap();
        }

        let ro_store = VaultStore::open_readonly(ro_dir.path());
        let sync_store = VaultStore::open(sync_dir.path()).unwrap();
        let initial_sync = sync_store.sync_from_disk_stats().unwrap();
        assert_eq!(initial_sync.files_scanned, 500);

        // Warmup
        for _ in 0..5 {
            let live = ro_store.list_live_full_notes_readonly(None).unwrap();
            assert_eq!(live.len(), 10);
            let s = sync_store.sync_from_disk_stats().unwrap();
            assert_eq!(s.files_scanned, 500);
            assert_eq!(s.files_read, 0);
            assert_eq!(s.write_tx_count, 0);
        }
        assert!(
            !ro_dir.path().join(INDEX_DB_NAME).exists(),
            "readonly scan must never create .index.db"
        );

        let mut ro_us: Vec<u128> = Vec::with_capacity(25);
        for _ in 0..25 {
            let t0 = Instant::now();
            let live = ro_store.list_live_full_notes_readonly(None).unwrap();
            let dt = t0.elapsed().as_micros();
            assert_eq!(black_box(live).len(), 10);
            ro_us.push(dt);
        }

        let mut sync_us: Vec<u128> = Vec::with_capacity(50);
        for _ in 0..50 {
            let t0 = Instant::now();
            let stats = sync_store.sync_from_disk_stats().unwrap();
            let dt = t0.elapsed().as_micros();
            assert_eq!(black_box(stats).files_read, 0);
            assert_eq!(stats.write_tx_count, 0);
            sync_us.push(dt);
        }

        let sample_raw = fs::read_to_string(ro_dir.path().join("live-00.md")).unwrap();
        let mut fm_us: Vec<u128> = Vec::with_capacity(50);
        for _ in 0..50 {
            let t0 = Instant::now();
            for _ in 0..100 {
                let (meta, body) = parse_markdown(
                    black_box(&sample_raw),
                    "live-00",
                    "2026-12-15T00:00:00Z",
                );
                let ser = serialize_markdown(black_box(&meta), black_box(&body));
                black_box(ser);
            }
            fm_us.push(t0.elapsed().as_micros());
        }

        ro_us.sort_unstable();
        sync_us.sort_unstable();
        fm_us.sort_unstable();
        let ro_med = ro_us[ro_us.len() / 2];
        let ro_mean = ro_us.iter().sum::<u128>() / ro_us.len() as u128;
        let sync_med = sync_us[sync_us.len() / 2];
        let sync_mean = sync_us.iter().sum::<u128>() / sync_us.len() as u128;
        let fm_med = fm_us[fm_us.len() / 2];
        let fm_mean = fm_us.iter().sum::<u128>() / fm_us.len() as u128;

        println!(
            "BENCH_500_NOTES readonly_list_live_us: min={} median={} mean={}",
            ro_us[0], ro_med, ro_mean
        );
        println!(
            "BENCH_500_NOTES steady_sync_us: min={} median={} mean={}",
            sync_us[0], sync_med, sync_mean
        );
        println!(
            "BENCH_500_NOTES frontmatter_100x_lf_us: min={} median={} mean={}",
            fm_us[0], fm_med, fm_mean
        );
    }
}
