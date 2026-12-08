use crate::frontmatter::{derive_preview, derive_title, parse_markdown, serialize_markdown};
use crate::types::{
    parse_rfc3339_utc, Note, NoteMeta, NoteSummary, Proposal, ProposalKind, ProposalStatus,
    UpdateNotePatch,
};
use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, UNIX_EPOCH};
use thiserror::Error;
use uuid::Uuid;

pub const STAMP_FILE_NAME: &str = ".proposals.stamp";
pub const INDEX_DB_NAME: &str = ".index.db";
pub const MAX_PROPOSAL_CONTENT_BYTES: usize = 4096;
pub const MAX_PROPOSAL_SOURCE_BYTES: usize = 160;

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
        if id.is_empty()
            || !id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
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
        Ok(conn)
    }

    fn init_db(&self) -> VaultResult<()> {
        let mut conn = self.connect()?;

        // Steady-state fast path: read-only schema check performs 0 write locks / 0 write tx.
        if schema_is_current(&conn)? {
            return Ok(());
        }

        // Serialize schema creation and v1 ALTER TABLE migrations inside an IMMEDIATE transaction
        // so concurrent openers never race on `duplicate column name`.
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
                note_id TEXT NOT NULL,
                source TEXT NOT NULL,
                kind TEXT NOT NULL DEFAULT 'insight',
                content TEXT NOT NULL,
                content_sha256 TEXT,
                status TEXT NOT NULL DEFAULT 'pending',
                created TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_proposals_note_status
                ON proposals(note_id, status, created DESC);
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

        tx.execute(
            "CREATE INDEX IF NOT EXISTS idx_proposals_dedup ON proposals(note_id, status, kind, content_sha256)",
            [],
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
        let mut stats = SyncStats::default();

        // 1. Read existing indexed file stats (pure read, no write transaction).
        let db_rows: HashMap<String, (Option<i64>, Option<i64>, Option<String>)> = {
            let mut stmt =
                conn.prepare("SELECT id, file_mtime_ns, file_size, content_sha256 FROM notes")?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    (
                        r.get::<_, Option<i64>>(1)?,
                        r.get::<_, Option<i64>>(2)?,
                        r.get::<_, Option<String>>(3)?,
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
        let mut disk_files: HashMap<String, (PathBuf, i64, i64)> = HashMap::new();
        for entry in fs::read_dir(&self.root)? {
            let entry = entry?;
            let path = entry.path();
            let Ok(file_meta) = fs::metadata(&path) else {
                continue;
            };
            if !file_meta.is_file() {
                continue;
            }
            let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
                continue;
            };
            if !ext.eq_ignore_ascii_case("md") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if stem.starts_with('.') {
                continue;
            }
            // Reject invalid or traversal stems cleanly without poisoning SQLite.
            if self.note_path(stem).is_err() {
                continue;
            }
            stats.files_scanned += 1;
            let (mtime_ns, size) = file_stat(&file_meta);
            disk_files.insert(stem.to_string(), (path, mtime_ns, size));
        }

        // 3. Identify deleted rows and stat-changed/new files.
        let mut to_delete: Vec<String> = db_rows
            .keys()
            .filter(|id| !disk_files.contains_key(*id))
            .cloned()
            .collect();

        let mut to_read: Vec<(String, PathBuf, i64, i64)> = Vec::new();
        for (stem, (path, mtime_ns, size)) in disk_files {
            match db_rows.get(&stem) {
                Some((Some(db_mtime), Some(db_size), Some(_)))
                    if *db_mtime == mtime_ns && *db_size == size =>
                {
                    // Stat matches exactly: zero file read needed.
                }
                _ => {
                    to_read.push((stem, path, mtime_ns, size));
                }
            }
        }

        // Steady-state fast path: 0 file reads, 0 write transactions!
        if to_read.is_empty() && to_delete.is_empty() {
            return Ok(stats);
        }

        // 4. Read only changed/new files and validate `meta.id == stem` via `note_path()`.
        let mut to_upsert: Vec<PendingUpsert> = Vec::new();
        for (stem, path, mtime_ns, size) in to_read {
            let raw = match fs::read_to_string(&path) {
                Ok(s) => s,
                Err(_) => continue,
            };
            stats.files_read += 1;
            let content_sha256 = sha256_hex(raw.as_bytes());
            let fallback_ts = file_modified_iso(&path);
            let (meta, body) = parse_markdown(&raw, &stem, &fallback_ts);

            // Enforce strict filename-stem == frontmatter id and safe path validation.
            if meta.id != stem || self.note_path(&meta.id).is_err() {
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

        // 5. Commit all index mutations in one transaction.
        let tx = conn.transaction()?;
        stats.write_tx_count = 1;

        for item in &to_upsert {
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

        for id in &to_delete {
            tx.execute("DELETE FROM notes WHERE id = ?1", params![id])?;
            tx.execute("DELETE FROM notes_fts WHERE id = ?1", params![id])?;
            stats.deleted += 1;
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
        let mut conn = self.connect()?;

        match fs::metadata(&path) {
            Ok(file_meta) if file_meta.is_file() => {
                let (mtime_ns, size) = file_stat(&file_meta);
                let existing = query_note_with_stat(&conn, id)?;
                if let Some((note, Some(db_mtime), Some(db_size), Some(_))) = existing {
                    if db_mtime == mtime_ns && db_size == size {
                        // Stat matches: 0 file reads, 0 SQLite write transactions!
                        return Ok(note);
                    }
                }

                // File is new or changed on disk: read, validate, and upsert on same connection.
                let raw = fs::read_to_string(&path)?;
                let content_sha256 = sha256_hex(raw.as_bytes());
                let fallback_ts = file_modified_iso(&path);
                let (meta, body) = parse_markdown(&raw, id, &fallback_ts);
                if meta.id != id || self.note_path(&meta.id).is_err() {
                    let tx = conn.transaction()?;
                    tx.execute("DELETE FROM notes WHERE id = ?1", params![id])?;
                    tx.execute("DELETE FROM notes_fts WHERE id = ?1", params![id])?;
                    tx.commit()?;
                    return Err(VaultError::InvalidId(meta.id));
                }

                let title = derive_title(&body);
                let preview = derive_preview(&body);
                let file_path = path.to_string_lossy().to_string();

                let tx = conn.transaction()?;
                upsert_note_in_tx(
                    &tx,
                    &meta,
                    &title,
                    &preview,
                    &body,
                    &file_path,
                    Some(mtime_ns),
                    Some(size),
                    Some(&content_sha256),
                )?;
                tx.commit()?;

                query_note_with_stat(&conn, id)?
                    .map(|(n, _, _, _)| n)
                    .ok_or_else(|| VaultError::NoteNotFound(id.to_string()))
            }
            Ok(_) | Err(_) => {
                // File missing on disk: clean up any stale index entry and report NoteNotFound.
                let has_row: bool = conn
                    .query_row("SELECT 1 FROM notes WHERE id = ?1", params![id], |_| Ok(()))
                    .optional()?
                    .is_some();
                if has_row {
                    let tx = conn.transaction()?;
                    tx.execute("DELETE FROM notes WHERE id = ?1", params![id])?;
                    tx.execute("DELETE FROM notes_fts WHERE id = ?1", params![id])?;
                    tx.commit()?;
                }
                Err(VaultError::NoteNotFound(id.to_string()))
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
        let current = self.get_note(id)?;
        let now = Utc::now().to_rfc3339();
        let next_workspace = match patch.workspace {
            Some(opt) => opt.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
            None => current.workspace,
        };
        let next_live_until = match patch.live_until {
            Some(Some(raw)) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    None
                } else if parse_rfc3339_utc(trimmed).is_some() {
                    Some(trimmed.to_string())
                } else {
                    return Err(VaultError::InvalidTimestamp(raw));
                }
            }
            Some(None) => None,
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
        self.write_and_index(&next_meta, &next_body, on_before_write)?;
        self.get_note(id)
    }

    pub fn delete_note(&self, id: &str) -> VaultResult<()> {
        let path = self.note_path(id)?;
        if path.exists() {
            fs::remove_file(&path)?;
        }
        let mut conn = self.connect()?;
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM notes WHERE id = ?1", params![id])?;
        tx.execute("DELETE FROM notes_fts WHERE id = ?1", params![id])?;
        tx.execute("DELETE FROM proposals WHERE note_id = ?1", params![id])?;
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

        let trimmed = query.trim();
        let clamped_limit = limit.clamp(1, 100);
        if trimmed.is_empty() {
            let all = list_notes_on_conn(&conn, workspace, live_only)?;
            return Ok(all.into_iter().skip(offset).take(clamped_limit).collect());
        }

        let ws_filter = workspace.map(str::trim).filter(|s| !s.is_empty());
        let now = Utc::now();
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
                    offset as i64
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

    pub fn add_proposal(
        &self,
        note_id: &str,
        source: &str,
        kind: ProposalKind,
        content: &str,
    ) -> VaultResult<Proposal> {
        let _ = self.get_note(note_id)?;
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
        let content_hash = sha256_hex(trimmed_content.as_bytes());

        let mut conn = self.connect()?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

        // Deduplicate pending proposals on (note_id, kind, sha256(content))
        let existing: Option<Proposal> = tx
            .query_row(
                "
                SELECT id, note_id, source, kind, content, status, created
                FROM proposals
                WHERE note_id = ?1
                  AND status = 'pending'
                  AND kind = ?2
                  AND (content_sha256 = ?3 OR (content_sha256 IS NULL AND content = ?4))
                ORDER BY created DESC
                LIMIT 1
                ",
                params![note_id, kind.as_str(), content_hash, trimmed_content],
                map_proposal_row,
            )
            .optional()?;

        if let Some(dup) = existing {
            tx.execute(
                "UPDATE proposals SET content_sha256 = ?1 WHERE id = ?2 AND content_sha256 IS NULL",
                params![content_hash, dup.id],
            )?;
            tx.commit()?;
            return Ok(dup);
        }

        let proposal = Proposal {
            id: Uuid::now_v7().to_string(),
            note_id: note_id.to_string(),
            source: clean_source,
            kind,
            content: trimmed_content.to_string(),
            status: ProposalStatus::Pending,
            created: Utc::now().to_rfc3339(),
        };

        tx.execute(
            "
            INSERT INTO proposals (id, note_id, source, kind, content, content_sha256, status, created)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
            ",
            params![
                proposal.id,
                proposal.note_id,
                proposal.source,
                proposal.kind.as_str(),
                proposal.content,
                content_hash,
                proposal.status.as_str(),
                proposal.created,
            ],
        )?;
        tx.commit()?;
        self.touch_proposal_stamp();
        Ok(proposal)
    }

    pub fn list_proposals(
        &self,
        note_id: &str,
        status_filter: Option<ProposalStatus>,
    ) -> VaultResult<Vec<Proposal>> {
        let conn = self.connect()?;
        let status_str = status_filter.map(|s| s.as_str().to_string());
        let mut stmt = conn.prepare(
            "
            SELECT id, note_id, source, kind, content, status, created
            FROM proposals
            WHERE note_id = ?1
              AND (?2 IS NULL OR status = ?2)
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
        let claimed = tx.execute(
            "UPDATE proposals SET status = 'accepted' WHERE id = ?1 AND status = 'pending'",
            params![proposal_id],
        )?;
        if claimed == 0 {
            // Already accepted or dismissed: strictly idempotent, never re-apply body mutation.
            drop(tx);
            return self.get_note(&proposal.note_id);
        }

        let path = self.note_path(&proposal.note_id)?;
        let current = read_note_fresh_for_tx(&tx, &proposal.note_id, &path)?;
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
        upsert_note_in_tx(
            &tx,
            &next_meta,
            &title,
            &preview,
            &merged_body,
            &path.to_string_lossy(),
            Some(mtime_ns),
            Some(size),
            Some(&content_sha256),
        )?;

        tx.commit()?;
        self.touch_proposal_stamp();
        self.get_note(&next_meta.id)
    }

    pub fn dismiss_proposal(&self, proposal_id: &str) -> VaultResult<()> {
        let conn = self.connect()?;
        let affected = conn.execute(
            "UPDATE proposals SET status = 'dismissed' WHERE id = ?1",
            params![proposal_id],
        )?;
        if affected == 0 {
            return Err(VaultError::ProposalNotFound(proposal_id.to_string()));
        }
        self.touch_proposal_stamp();
        Ok(())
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

        // Register self-write hash BEFORE writing to disk.
        on_before_write(&meta.id, &content_sha256);

        self.write_file_atomic(&meta.id, &path, content.as_bytes())?;
        let (mtime_ns, size) = fs::metadata(&path)
            .map(|m| file_stat(&m))
            .unwrap_or((0, content.len() as i64));

        let title = derive_title(body);
        let preview = derive_preview(body);
        let mut conn = self.connect()?;
        let tx = conn.transaction()?;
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

        let mut last_err: Option<std::io::Error> = None;
        for attempt in 0..8u64 {
            match fs::rename(&tmp_path, path) {
                Ok(()) => return Ok(()),
                Err(err) => {
                    let is_exists = err.kind() == std::io::ErrorKind::AlreadyExists
                        || err.raw_os_error() == Some(183);
                    let is_retryable = is_exists
                        || matches!(
                            err.kind(),
                            std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::WouldBlock
                        )
                        || matches!(err.raw_os_error(), Some(5) | Some(32));

                    if !is_retryable {
                        let _ = fs::remove_file(&tmp_path);
                        return Err(err.into());
                    }

                    if is_exists && path.exists() {
                        let bak_path = self.root.join(format!(
                            ".{}.{}.{}.bak",
                            id,
                            std::process::id(),
                            nonce
                        ));
                        if fs::rename(path, &bak_path).is_ok() {
                            match fs::rename(&tmp_path, path) {
                                Ok(()) => {
                                    let _ = fs::remove_file(&bak_path);
                                    return Ok(());
                                }
                                Err(err2) => {
                                    let _ = fs::rename(&bak_path, path);
                                    last_err = Some(err2);
                                }
                            }
                        } else {
                            last_err = Some(err);
                        }
                    } else {
                        last_err = Some(err);
                    }

                    std::thread::sleep(Duration::from_millis(5 * (attempt + 1)));
                }
            }
        }

        let _ = fs::remove_file(&tmp_path);
        Err(last_err
            .unwrap_or_else(|| std::io::Error::other("atomic rename failed"))
            .into())
    }

    fn touch_proposal_stamp(&self) {
        let ts = Utc::now().timestamp_nanos_opt().unwrap_or(0).to_string();
        let _ = fs::write(self.stamp_path(), ts);
    }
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
    Ok(prop_cols.contains("content_sha256"))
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

fn query_note_with_stat(
    conn: &Connection,
    id: &str,
) -> rusqlite::Result<Option<(Note, Option<i64>, Option<i64>, Option<String>)>> {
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

fn read_note_fresh_for_tx(
    tx: &rusqlite::Transaction<'_>,
    id: &str,
    path: &Path,
) -> VaultResult<Note> {
    if path.is_file() {
        let raw = fs::read_to_string(path)?;
        let fallback_ts = file_modified_iso(path);
        let (meta, body) = parse_markdown(&raw, id, &fallback_ts);
        if meta.id != id {
            return Err(VaultError::InvalidId(meta.id));
        }
        let title = derive_title(&body);
        let pending_proposals: usize = tx.query_row(
            "SELECT COUNT(*) FROM proposals WHERE note_id = ?1 AND status = 'pending'",
            params![id],
            |r| r.get::<_, i64>(0),
        )? as usize;
        return Ok(Note {
            id: meta.id,
            title,
            body,
            live: meta.live,
            live_until: meta.live_until,
            workspace: meta.workspace,
            pinned: meta.pinned,
            created: meta.created,
            updated: meta.updated,
            file_path: path.to_string_lossy().to_string(),
            pending_proposals,
        });
    }

    query_note_with_stat(tx, id)?
        .map(|(n, _, _, _)| n)
        .ok_or_else(|| VaultError::NoteNotFound(id.to_string()))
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
    Ok(Proposal {
        id: r.get(0)?,
        note_id: r.get(1)?,
        source: r.get(2)?,
        kind: ProposalKind::parse(&kind_str),
        content: r.get(4)?,
        status: ProposalStatus::parse(&st_str),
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

    tx.execute("DELETE FROM notes_fts WHERE id = ?1", params![meta.id])?;
    tx.execute(
        "INSERT INTO notes_fts (id, title, body, workspace) VALUES (?1, ?2, ?3, ?4)",
        params![
            meta.id,
            title,
            body,
            meta.workspace.as_deref().unwrap_or(""),
        ],
    )?;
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

fn file_modified_iso(path: &Path) -> String {
    fs::metadata(path)
        .and_then(|m| m.modified())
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
}
