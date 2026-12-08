use crate::frontmatter::{derive_preview, derive_title, parse_markdown, serialize_markdown};
use crate::types::{
    Note, NoteMeta, NoteSummary, Proposal, ProposalKind, ProposalStatus, UpdateNotePatch,
};
use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use thiserror::Error;
use uuid::Uuid;

pub const STAMP_FILE_NAME: &str = ".proposals.stamp";
pub const INDEX_DB_NAME: &str = ".index.db";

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
}

pub type VaultResult<T> = Result<T, VaultError>;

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

    fn note_path(&self, id: &str) -> VaultResult<PathBuf> {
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
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.busy_timeout(std::time::Duration::from_millis(5000))?;
        Ok(conn)
    }

    fn init_db(&self) -> VaultResult<()> {
        let conn = self.connect()?;
        conn.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS notes (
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
                status TEXT NOT NULL DEFAULT 'pending',
                created TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_proposals_note_status
                ON proposals(note_id, status, created DESC);
            ",
        )?;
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

    /// Re-scan all `.md` files on disk and synchronize SQLite + FTS5 index cleanly.
    pub fn sync_from_disk(&self) -> VaultResult<()> {
        let mut conn = self.connect()?;
        let mut seen_ids = HashSet::new();
        let tx = conn.transaction()?;

        for entry in fs::read_dir(&self.root)? {
            let entry = entry?;
            let path = entry.path();
            if !path.is_file() {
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

            let raw = match fs::read_to_string(&path) {
                Ok(s) => s,
                Err(_) => continue,
            };
            let fallback_ts = file_modified_iso(&path);
            let (meta, body) = parse_markdown(&raw, stem, &fallback_ts);
            let title = derive_title(&body);
            let preview = derive_preview(&body);
            let file_path = path.to_string_lossy().to_string();

            seen_ids.insert(meta.id.clone());
            upsert_note_in_tx(&tx, &meta, &title, &preview, &body, &file_path)?;
        }

        let indexed_ids: Vec<String> = {
            let mut stmt = tx.prepare("SELECT id FROM notes")?;
            let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
            rows.filter_map(Result::ok).collect()
        };

        for id in indexed_ids {
            if !seen_ids.contains(&id) {
                tx.execute("DELETE FROM notes WHERE id = ?1", params![id])?;
                tx.execute("DELETE FROM notes_fts WHERE id = ?1", params![id])?;
            }
        }

        tx.commit()?;
        Ok(())
    }

    pub fn create_note(
        &self,
        body: Option<String>,
        workspace: Option<String>,
        live: bool,
    ) -> VaultResult<Note> {
        let now = Utc::now().to_rfc3339();
        let id = Uuid::now_v7().to_string();
        let clean_workspace = workspace
            .map(|w| w.trim().to_string())
            .filter(|w| !w.is_empty());
        let meta = NoteMeta {
            id: id.clone(),
            live,
            workspace: clean_workspace,
            pinned: false,
            created: now.clone(),
            updated: now,
        };
        let body_text = body.unwrap_or_default();
        self.write_and_index(&meta, &body_text)?;
        self.get_note(&id)
    }

    pub fn get_note(&self, id: &str) -> VaultResult<Note> {
        let path = self.note_path(id)?;
        if path.exists() {
            if let Ok(raw) = fs::read_to_string(&path) {
                let fallback_ts = file_modified_iso(&path);
                let (meta, body) = parse_markdown(&raw, id, &fallback_ts);
                let title = derive_title(&body);
                let preview = derive_preview(&body);
                let mut conn = self.connect()?;
                let tx = conn.transaction()?;
                upsert_note_in_tx(
                    &tx,
                    &meta,
                    &title,
                    &preview,
                    &body,
                    &path.to_string_lossy(),
                )?;
                tx.commit()?;
            }
        }

        let conn = self.connect()?;
        let row = conn
            .query_row(
                "
                SELECT n.id, n.title, n.body, n.live, n.workspace, n.pinned,
                       n.created, n.updated, n.file_path,
                       (SELECT COUNT(*) FROM proposals p WHERE p.note_id = n.id AND p.status = 'pending')
                FROM notes n
                WHERE n.id = ?1
                ",
                params![id],
                |r| {
                    Ok(Note {
                        id: r.get(0)?,
                        title: r.get(1)?,
                        body: r.get(2)?,
                        live: r.get::<_, i64>(3)? != 0,
                        workspace: r.get(4)?,
                        pinned: r.get::<_, i64>(5)? != 0,
                        created: r.get(6)?,
                        updated: r.get(7)?,
                        file_path: r.get(8)?,
                        pending_proposals: r.get::<_, i64>(9)? as usize,
                    })
                },
            )
            .optional()?;

        row.ok_or_else(|| VaultError::NoteNotFound(id.to_string()))
    }

    pub fn update_note(&self, id: &str, patch: UpdateNotePatch) -> VaultResult<Note> {
        let current = self.get_note(id)?;
        let now = Utc::now().to_rfc3339();
        let next_workspace = match patch.workspace {
            Some(opt) => opt.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()),
            None => current.workspace,
        };
        let next_meta = NoteMeta {
            id: current.id.clone(),
            live: patch.live.unwrap_or(current.live),
            workspace: next_workspace,
            pinned: patch.pinned.unwrap_or(current.pinned),
            created: current.created,
            updated: now,
        };
        let next_body = patch.body.unwrap_or(current.body);
        self.write_and_index(&next_meta, &next_body)?;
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
        self.sync_from_disk()?;
        let conn = self.connect()?;
        let ws_filter = workspace.map(str::trim).filter(|s| !s.is_empty());

        let sql = "
            SELECT n.id, n.title, n.preview, n.live, n.workspace, n.pinned,
                   n.created, n.updated,
                   (SELECT COUNT(*) FROM proposals p WHERE p.note_id = n.id AND p.status = 'pending')
            FROM notes n
            WHERE (?1 = 0 OR n.live = 1)
              AND (?2 IS NULL OR lower(COALESCE(n.workspace, '')) = lower(?2))
            ORDER BY n.pinned DESC, n.updated DESC
        ";
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt.query_map(params![if live_only { 1 } else { 0 }, ws_filter], |r| {
            Ok(NoteSummary {
                id: r.get(0)?,
                title: r.get(1)?,
                preview: r.get(2)?,
                live: r.get::<_, i64>(3)? != 0,
                workspace: r.get(4)?,
                pinned: r.get::<_, i64>(5)? != 0,
                created: r.get(6)?,
                updated: r.get(7)?,
                pending_proposals: r.get::<_, i64>(8)? as usize,
            })
        })?;

        let mut results = Vec::new();
        for row in rows {
            results.push(row?);
        }
        Ok(results)
    }

    pub fn list_live_full_notes(&self, workspace: Option<&str>) -> VaultResult<Vec<Note>> {
        let summaries = self.list_notes(workspace, true)?;
        let mut full = Vec::with_capacity(summaries.len());
        for s in summaries {
            if let Ok(note) = self.get_note(&s.id) {
                full.push(note);
            }
        }
        Ok(full)
    }

    pub fn search_notes(
        &self,
        query: &str,
        workspace: Option<&str>,
        live_only: bool,
        limit: usize,
    ) -> VaultResult<Vec<NoteSummary>> {
        self.sync_from_disk()?;
        let trimmed = query.trim();
        if trimmed.is_empty() {
            let mut all = self.list_notes(workspace, live_only)?;
            all.truncate(limit.max(1));
            return Ok(all);
        }

        let conn = self.connect()?;
        let ws_filter = workspace.map(str::trim).filter(|s| !s.is_empty());
        let fts_query = build_fts_query(trimmed);

        let sql = "
            SELECT n.id, n.title, n.preview, n.live, n.workspace, n.pinned,
                   n.created, n.updated,
                   (SELECT COUNT(*) FROM proposals p WHERE p.note_id = n.id AND p.status = 'pending')
            FROM notes_fts f
            JOIN notes n ON n.id = f.id
            WHERE notes_fts MATCH ?1
              AND (?2 = 0 OR n.live = 1)
              AND (?3 IS NULL OR lower(COALESCE(n.workspace, '')) = lower(?3))
            ORDER BY bm25(notes_fts, 4.0, 1.0, 2.0), n.updated DESC
            LIMIT ?4
        ";

        let mut stmt = conn.prepare(sql)?;
        let rows = stmt.query_map(
            params![
                fts_query,
                if live_only { 1 } else { 0 },
                ws_filter,
                limit.clamp(1, 100) as i64
            ],
            |r| {
                Ok(NoteSummary {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    preview: r.get(2)?,
                    live: r.get::<_, i64>(3)? != 0,
                    workspace: r.get(4)?,
                    pinned: r.get::<_, i64>(5)? != 0,
                    created: r.get(6)?,
                    updated: r.get(7)?,
                    pending_proposals: r.get::<_, i64>(8)? as usize,
                })
            },
        );

        match rows {
            Ok(iter) => {
                let mut results = Vec::new();
                for row in iter {
                    results.push(row?);
                }
                Ok(results)
            }
            Err(_) => {
                let pattern = format!("%{}%", trimmed.to_lowercase());
                let mut fallback = conn.prepare(
                    "
                    SELECT n.id, n.title, n.preview, n.live, n.workspace, n.pinned,
                           n.created, n.updated,
                           (SELECT COUNT(*) FROM proposals p WHERE p.note_id = n.id AND p.status = 'pending')
                    FROM notes n
                    WHERE (lower(n.title) LIKE ?1 OR lower(n.body) LIKE ?1 OR lower(COALESCE(n.workspace, '')) LIKE ?1)
                      AND (?2 = 0 OR n.live = 1)
                      AND (?3 IS NULL OR lower(COALESCE(n.workspace, '')) = lower(?3))
                    ORDER BY n.updated DESC
                    LIMIT ?4
                    ",
                )?;
                let iter = fallback.query_map(
                    params![
                        pattern,
                        if live_only { 1 } else { 0 },
                        ws_filter,
                        limit.clamp(1, 100) as i64
                    ],
                    |r| {
                        Ok(NoteSummary {
                            id: r.get(0)?,
                            title: r.get(1)?,
                            preview: r.get(2)?,
                            live: r.get::<_, i64>(3)? != 0,
                            workspace: r.get(4)?,
                            pinned: r.get::<_, i64>(5)? != 0,
                            created: r.get(6)?,
                            updated: r.get(7)?,
                            pending_proposals: r.get::<_, i64>(8)? as usize,
                        })
                    },
                )?;
                let mut results = Vec::new();
                for row in iter {
                    results.push(row?);
                }
                Ok(results)
            }
        }
    }

    pub fn add_proposal(
        &self,
        note_id: &str,
        source: &str,
        kind: ProposalKind,
        content: &str,
    ) -> VaultResult<Proposal> {
        let _ = self.get_note(note_id)?;
        let proposal = Proposal {
            id: Uuid::now_v7().to_string(),
            note_id: note_id.to_string(),
            source: if source.trim().is_empty() {
                "Antigravity".to_string()
            } else {
                source.trim().to_string()
            },
            kind,
            content: content.trim().to_string(),
            status: ProposalStatus::Pending,
            created: Utc::now().to_rfc3339(),
        };

        let conn = self.connect()?;
        conn.execute(
            "
            INSERT INTO proposals (id, note_id, source, kind, content, status, created)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
            ",
            params![
                proposal.id,
                proposal.note_id,
                proposal.source,
                proposal.kind.as_str(),
                proposal.content,
                proposal.status.as_str(),
                proposal.created,
            ],
        )?;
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
        let rows = stmt.query_map(params![note_id, status_str], |r| {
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
        })?;
        let mut list = Vec::new();
        for row in rows {
            list.push(row?);
        }
        Ok(list)
    }

    pub fn accept_proposal(&self, proposal_id: &str) -> VaultResult<Note> {
        let proposal = self.get_proposal(proposal_id)?;
        let note = self.get_note(&proposal.note_id)?;

        let merged_body = match proposal.kind {
            ProposalKind::Title => {
                let heading = if proposal.content.starts_with('#') {
                    proposal.content.clone()
                } else {
                    format!("# {}", proposal.content)
                };
                if note.body.trim().is_empty() {
                    format!("{heading}\n")
                } else if note.body.trim_start().starts_with('#') {
                    let rest: String = note.body.lines().skip(1).collect::<Vec<_>>().join("\n");
                    format!("{heading}\n{rest}")
                } else {
                    format!("{heading}\n\n{}", note.body)
                }
            }
            ProposalKind::Task => {
                let line = if proposal.content.starts_with("- [") {
                    proposal.content.clone()
                } else {
                    format!("- [ ] {}", proposal.content)
                };
                append_block(&note.body, &line)
            }
            _ => append_block(&note.body, &proposal.content),
        };

        let _ = self.update_note(
            &note.id,
            UpdateNotePatch {
                body: Some(merged_body),
                ..Default::default()
            },
        )?;

        let conn = self.connect()?;
        conn.execute(
            "UPDATE proposals SET status = 'accepted' WHERE id = ?1",
            params![proposal_id],
        )?;
        self.touch_proposal_stamp();
        self.get_note(&note.id)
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

    fn get_proposal(&self, proposal_id: &str) -> VaultResult<Proposal> {
        let conn = self.connect()?;
        conn.query_row(
            "SELECT id, note_id, source, kind, content, status, created FROM proposals WHERE id = ?1",
            params![proposal_id],
            |r| {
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
            },
        )
        .optional()?
        .ok_or_else(|| VaultError::ProposalNotFound(proposal_id.to_string()))
    }

    fn write_and_index(&self, meta: &NoteMeta, body: &str) -> VaultResult<()> {
        let path = self.note_path(&meta.id)?;
        let content = serialize_markdown(meta, body);

        let tmp_path = self.root.join(format!(".{}.tmp", meta.id));
        fs::write(&tmp_path, content.as_bytes())?;
        if fs::rename(&tmp_path, &path).is_err() {
            fs::write(&path, content.as_bytes())?;
            let _ = fs::remove_file(&tmp_path);
        }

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
        )?;
        tx.commit()?;
        Ok(())
    }

    fn touch_proposal_stamp(&self) {
        let ts = Utc::now().timestamp_nanos_opt().unwrap_or(0).to_string();
        let _ = fs::write(self.stamp_path(), ts);
    }
}

fn upsert_note_in_tx(
    tx: &rusqlite::Transaction<'_>,
    meta: &NoteMeta,
    title: &str,
    preview: &str,
    body: &str,
    file_path: &str,
) -> rusqlite::Result<()> {
    tx.execute(
        "
        INSERT INTO notes (id, title, preview, body, live, workspace, pinned, created, updated, file_path)
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
        ON CONFLICT(id) DO UPDATE SET
            title = excluded.title,
            preview = excluded.preview,
            body = excluded.body,
            live = excluded.live,
            workspace = excluded.workspace,
            pinned = excluded.pinned,
            created = excluded.created,
            updated = excluded.updated,
            file_path = excluded.file_path
        ",
        params![
            meta.id,
            title,
            preview,
            body,
            if meta.live { 1 } else { 0 },
            meta.workspace,
            if meta.pinned { 1 } else { 0 },
            meta.created,
            meta.updated,
            file_path,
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

fn append_block(existing: &str, addition: &str) -> String {
    let base = existing.trim_end();
    if base.is_empty() {
        format!("{}\n", addition.trim())
    } else {
        format!("{base}\n\n{}\n", addition.trim())
    }
}

fn build_fts_query(raw: &str) -> String {
    let tokens: Vec<String> = raw
        .split_whitespace()
        .map(|t| {
            let clean: String = t
                .chars()
                .filter(|c| c.is_alphanumeric() || *c == '_' || *c == '-')
                .collect();
            clean
        })
        .filter(|t| !t.is_empty())
        .map(|t| format!("\"{}\"*", t))
        .collect();
    if tokens.is_empty() {
        format!("\"{}\"", raw.replace('"', ""))
    } else {
        tokens.join(" AND ")
    }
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
}
