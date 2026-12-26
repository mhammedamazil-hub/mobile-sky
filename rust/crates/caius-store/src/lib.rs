//! SQLite-backed storage for Caius (SPEC §7). Numbered, forward-only
//! migrations (DB-01), a backup before any migration runs against an existing
//! database (DB-02), and FTS5 tables kept in sync with triggers (DB-03).
//!
//! The store owns one SQLite connection and is not `Sync`; callers share it
//! behind a `Mutex` or give each task its own `Store`.

#![forbid(unsafe_code)]

mod migrations;

use caius_types::*;
use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use std::path::{Path, PathBuf};
use std::str::FromStr;

pub use migrations::MIGRATIONS;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("sqlite error: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("not found: {0}")]
    NotFound(&'static str),
}

pub type Result<T> = std::result::Result<T, StoreError>;

/// Default on-disk location for the database (`<data dir>/caius.db`).
pub fn default_db_path() -> PathBuf {
    match directories::ProjectDirs::from("", "", "caius") {
        Some(dirs) => dirs.data_dir().join("caius.db"),
        None => PathBuf::from("caius.db"),
    }
}

/// Current Unix time in seconds.
pub fn ts() -> i64 {
    Utc::now().timestamp()
}

/// Derive a session title from the first line of a message.
pub fn derive_title(text: &str) -> String {
    let line: String = text.lines().next().unwrap_or("").trim().chars().take(80).collect();
    if line.is_empty() {
        "New chat".to_string()
    } else {
        line
    }
}

pub struct Store {
    conn: Connection,
}

impl Store {
    /// Open (creating if needed) the database at `path` and migrate it.
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        // WAL improves concurrency between the daemon and CLI readers.
        conn.pragma_update(None, "journal_mode", "WAL")?;
        let mut store = Store { conn };
        store.migrate()?;
        Ok(store)
    }

    /// Open a private in-memory database (tests and ephemeral runs).
    pub fn open_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        let mut store = Store { conn };
        store.migrate()?;
        Ok(store)
    }

    /// Current schema version (0 for a fresh database).
    pub fn schema_version(&self) -> Result<usize> {
        let v: Option<String> = self
            .conn
            .query_row("SELECT value FROM _meta WHERE key='version'", [], |r| r.get(0))
            .optional()?;
        Ok(v.and_then(|s| s.parse().ok()).unwrap_or(0))
    }

    fn migrate(&mut self) -> Result<()> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS _meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);",
        )?;
        let current = self.schema_version()?;
        if current >= MIGRATIONS.len() {
            return Ok(());
        }
        // DB-02: back up an existing database before changing its schema.
        if current > 0 {
            self.backup()?;
        }
        let tx = self.conn.transaction()?;
        for sql in &MIGRATIONS[current..] {
            tx.execute_batch(sql)?;
        }
        tx.execute(
            "INSERT INTO _meta(key,value) VALUES('version',?1)
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![MIGRATIONS.len().to_string()],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Copy the database next to itself as `<name>.<timestamp>.bak`.
    /// Returns the backup path. In-memory databases are not backed up.
    pub fn backup(&self) -> Result<PathBuf> {
        let base = self
            .conn
            .path()
            // rusqlite reports the file name as `&str`; in-memory is "".
            .filter(|p| !p.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("caius.db"));
        let backup_path = base.with_extension(format!("{}.bak", Utc::now().format("%Y%m%d%H%M%S%f")));
        self.conn
            .backup(rusqlite::DatabaseName::Main, &backup_path, None)?;
        Ok(backup_path)
    }
}

// ---- Projects ---------------------------------------------------------------

impl Store {
    pub fn create_project(&self, p: &ProjectRow) -> Result<()> {
        self.conn.execute(
            "INSERT INTO project(id,name,root_path,instructions,created_at,updated_at,archived_at)
             VALUES(?1,?2,?3,?4,?5,?6,NULL)",
            params![p.id.to_string(), p.name, p.root_path, p.instructions, p.created_at, p.updated_at],
        )?;
        Ok(())
    }

    pub fn get_project(&self, id: ProjectId) -> Result<ProjectRow> {
        self.conn
            .query_row(
                "SELECT id,name,root_path,instructions,created_at,updated_at FROM project WHERE id=?1",
                params![id.to_string()],
                project_from_row,
            )
            .map_err(|_| StoreError::NotFound("project"))
    }

    pub fn list_projects(&self) -> Result<Vec<ProjectRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT id,name,root_path,instructions,created_at,updated_at FROM project
             WHERE archived_at IS NULL ORDER BY updated_at DESC",
        )?;
        let rows = stmt.query_map([], project_from_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn update_project_instructions(&self, id: ProjectId, instructions: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE project SET instructions=?1, updated_at=?2 WHERE id=?3",
            params![instructions, ts(), id.to_string()],
        )?;
        Ok(())
    }
}

// ---- Sessions ---------------------------------------------------------------

const SESSION_COLS: &str =
    "id,project_id,mode,title,parent_id,fork_point,status,created_at,updated_at";

impl Store {
    pub fn create_session(&self, s: &SessionRow) -> Result<()> {
        self.conn.execute(
            "INSERT INTO session(id,project_id,mode,title,parent_id,fork_point,status,created_at,updated_at)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            params![
                s.id.to_string(),
                s.project_id.map(|p| p.to_string()),
                s.mode.to_string(),
                s.title,
                s.parent_id.map(|p| p.to_string()),
                s.fork_point,
                s.status,
                s.created_at,
                s.updated_at
            ],
        )?;
        Ok(())
    }

    pub fn get_session(&self, id: SessionId) -> Result<SessionRow> {
        self.conn
            .query_row(
                &format!("SELECT {SESSION_COLS} FROM session WHERE id=?1"),
                params![id.to_string()],
                session_from_row,
            )
            .map_err(|_| StoreError::NotFound("session"))
    }

    /// Recent sessions, or sessions whose messages match `query` (FTS5 syntax).
    pub fn list_sessions(&self, query: Option<&str>) -> Result<Vec<SessionRow>> {
        let rows = match query {
            Some(q) => {
                let sql = "SELECT DISTINCT s.id,s.project_id,s.mode,s.title,s.parent_id,s.fork_point,s.status,s.created_at,s.updated_at
                           FROM block_fts
                           JOIN block b ON b.rowid = block_fts.rowid
                           JOIN message m ON m.id = b.message_id
                           JOIN session s ON s.id = m.session_id
                           WHERE block_fts MATCH ?1
                           ORDER BY s.updated_at DESC LIMIT 200";
                let mut stmt = self.conn.prepare(sql)?;
                let v = stmt.query_map(params![q], session_from_row)?;
                v.collect::<rusqlite::Result<Vec<_>>>()?
            }
            None => {
                let sql = format!("SELECT {SESSION_COLS} FROM session ORDER BY updated_at DESC LIMIT 200");
                let mut stmt = self.conn.prepare(&sql)?;
                let v = stmt.query_map([], session_from_row)?;
                v.collect::<rusqlite::Result<Vec<_>>>()?
            }
        };
        Ok(rows)
    }

    pub fn set_session_status(&self, id: SessionId, status: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE session SET status=?1, updated_at=?2 WHERE id=?3",
            params![status, ts(), id.to_string()],
        )?;
        Ok(())
    }
}

// ---- Messages & blocks ------------------------------------------------------

impl Store {
    pub fn create_message(&self, m: &MessageRow) -> Result<()> {
        self.conn.execute(
            "INSERT INTO message(id,session_id,seq,role,created_at) VALUES(?1,?2,?3,?4,?5)",
            params![
                m.id.to_string(),
                m.session_id.to_string(),
                m.seq,
                role_str(m.role),
                m.created_at
            ],
        )?;
        Ok(())
    }

    pub fn list_messages(&self, session: SessionId) -> Result<Vec<MessageRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT id,session_id,seq,role,created_at FROM message WHERE session_id=?1 ORDER BY seq",
        )?;
        let rows = stmt.query_map(params![session.to_string()], message_from_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// The next free sequence number in a session (1-based).
    pub fn next_message_seq(&self, session: SessionId) -> Result<i64> {
        // MAX() always yields one row (NULL when empty).
        let max: Option<i64> = self.conn.query_row(
            "SELECT MAX(seq) FROM message WHERE session_id=?1",
            params![session.to_string()],
            |r| r.get(0),
        )?;
        Ok(max.unwrap_or(0) + 1)
    }

    pub fn add_block(&self, b: &BlockRow) -> Result<()> {
        self.conn.execute(
            "INSERT INTO block(id,message_id,idx,kind,body,full_ref,token_est) VALUES(?1,?2,?3,?4,?5,?6,?7)",
            params![
                b.id.to_string(),
                b.message_id.to_string(),
                b.idx,
                b.kind,
                b.body,
                b.full_ref,
                b.token_est
            ],
        )?;
        Ok(())
    }

    pub fn blocks_for_message(&self, message: MessageId) -> Result<Vec<BlockRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT id,message_id,idx,kind,body,full_ref,token_est FROM block WHERE message_id=?1 ORDER BY idx",
        )?;
        let rows = stmt.query_map(params![message.to_string()], block_from_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Full-text search over message blocks (DB-03). Returns best matches first.
    pub fn search_blocks(&self, q: &str, limit: u32) -> Result<Vec<BlockRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT b.id,b.message_id,b.idx,b.kind,b.body,b.full_ref,b.token_est
             FROM block_fts
             JOIN block b ON b.rowid = block_fts.rowid
             WHERE block_fts MATCH ?1 ORDER BY block_fts.rank LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![q, limit], block_from_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }
}

// ---- Runs / approvals / checkpoints / usage ---------------------------------

impl Store {
    pub fn create_run(&self, r: &RunRow) -> Result<()> {
        self.conn.execute(
            "INSERT INTO run(id,session_id,state,goal,plan,evidence,started_at,ended_at,stop_reason)
             VALUES(?1,?2,?3,?4,?5,?6,?7,NULL,NULL)",
            params![
                r.id.to_string(),
                r.session_id.to_string(),
                r.state,
                r.goal,
                r.plan,
                r.evidence,
                r.started_at
            ],
        )?;
        Ok(())
    }

    pub fn update_run_state(&self, id: RunId, state: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE run SET state=?1 WHERE id=?2",
            params![state, id.to_string()],
        )?;
        Ok(())
    }

    pub fn finish_run(&self, id: RunId, stop_reason: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE run SET state='done', ended_at=?1, stop_reason=?2 WHERE id=?3",
            params![ts(), stop_reason, id.to_string()],
        )?;
        Ok(())
    }

    pub fn create_approval(&self, a: &ApprovalRow) -> Result<()> {
        self.conn.execute(
            "INSERT INTO approval(id,run_id,tool,summary,detail,risk,state,decided_by,created_at,decided_at,expires_at)
             VALUES(?1,?2,?3,?4,?5,?6,'pending',NULL,?7,NULL,?8)",
            params![
                a.id.to_string(),
                a.run_id.to_string(),
                a.tool,
                a.summary,
                a.detail,
                a.risk.to_string(),
                a.created_at,
                a.expires_at
            ],
        )?;
        Ok(())
    }

    pub fn get_approval(&self, id: ApprovalId) -> Result<ApprovalRow> {
        self.conn
            .query_row(
                "SELECT id,run_id,tool,summary,detail,risk,state,decided_by,created_at,decided_at,expires_at
                 FROM approval WHERE id=?1",
                params![id.to_string()],
                approval_from_row,
            )
            .map_err(|_| StoreError::NotFound("approval"))
    }

    /// Record a decision. `state` is e.g. `approved`, `denied`, `expired`.
    pub fn resolve_approval(&self, id: ApprovalId, state: &str, decided_by: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE approval SET state=?1, decided_by=?2, decided_at=?3 WHERE id=?4",
            params![state, decided_by, ts(), id.to_string()],
        )?;
        Ok(())
    }

    pub fn create_checkpoint(&self, c: &CheckpointRow) -> Result<()> {
        self.conn.execute(
            "INSERT INTO checkpoint(id,run_id,kind,reference,created_at) VALUES(?1,?2,?3,?4,?5)",
            params![c.id.to_string(), c.run_id.to_string(), c.kind, c.reference, c.created_at],
        )?;
        Ok(())
    }

    pub fn checkpoints_for_run(&self, run: RunId) -> Result<Vec<CheckpointRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT id,run_id,kind,reference,created_at FROM checkpoint WHERE run_id=?1 ORDER BY created_at",
        )?;
        let rows = stmt.query_map(params![run.to_string()], checkpoint_from_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn add_usage(&self, u: &UsageRow) -> Result<()> {
        self.conn.execute(
            "INSERT INTO usage(id,run_id,provider,model,input_tokens,cache_write,cache_read,output_tokens,cost_micros,estimated,created_at)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
            params![
                u.id.to_string(),
                u.run_id.map(|r| r.to_string()),
                u.provider,
                u.model,
                u.input_tokens,
                u.cache_write,
                u.cache_read,
                u.output_tokens,
                u.cost_micros,
                u.estimated,
                u.created_at
            ],
        )?;
        Ok(())
    }
}

// ---- Memory & decisions -----------------------------------------------------

const MEMORY_COLS: &str = "id,scope,project_id,session_id,subject,fact,origin,source_msg,model,confidence,superseded_by,created_at,last_used_at,use_count,pinned";

impl Store {
    pub fn create_memory(&self, m: &MemoryRow) -> Result<()> {
        self.conn.execute(
            "INSERT INTO memory(id,scope,project_id,session_id,subject,fact,origin,source_msg,model,confidence,superseded_by,created_at,last_used_at,use_count,pinned)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,NULL,?11,NULL,0,?12)",
            params![
                m.id.to_string(),
                m.scope,
                m.project_id.map(|p| p.to_string()),
                m.session_id.map(|s| s.to_string()),
                m.subject,
                m.fact,
                m.origin,
                m.source_msg.map(|x| x.to_string()),
                m.model,
                m.confidence,
                m.created_at,
                m.pinned
            ],
        )?;
        Ok(())
    }

    /// Full-text memory search over active (non-superseded) memories.
    /// `scope` restricts to one scope when given.
    pub fn search_memory(&self, q: &str, scope: Option<&str>, limit: u32) -> Result<Vec<MemoryRow>> {
        let rows = match scope {
            Some(s) => {
                let sql = "SELECT m.id,m.scope,m.project_id,m.session_id,m.subject,m.fact,m.origin,m.source_msg,m.model,m.confidence,m.superseded_by,m.created_at,m.last_used_at,m.use_count,m.pinned
                           FROM memory_fts JOIN memory m ON m.rowid = memory_fts.rowid
                           WHERE memory_fts MATCH ?1 AND m.scope = ?2 AND m.superseded_by IS NULL
                           ORDER BY memory_fts.rank LIMIT ?3";
                let mut stmt = self.conn.prepare(sql)?;
                let v = stmt.query_map(params![q, s, limit], memory_from_row)?;
                v.collect::<rusqlite::Result<Vec<_>>>()?
            }
            None => {
                let sql = "SELECT m.id,m.scope,m.project_id,m.session_id,m.subject,m.fact,m.origin,m.source_msg,m.model,m.confidence,m.superseded_by,m.created_at,m.last_used_at,m.use_count,m.pinned
                           FROM memory_fts JOIN memory m ON m.rowid = memory_fts.rowid
                           WHERE memory_fts MATCH ?1 AND m.superseded_by IS NULL
                           ORDER BY memory_fts.rank LIMIT ?2";
                let mut stmt = self.conn.prepare(sql)?;
                let v = stmt.query_map(params![q, limit], memory_from_row)?;
                v.collect::<rusqlite::Result<Vec<_>>>()?
            }
        };
        Ok(rows)
    }

    /// All active memories in a scope, newest first.
    pub fn memories_in_scope(&self, scope: &str) -> Result<Vec<MemoryRow>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {MEMORY_COLS} FROM memory WHERE scope=?1 AND superseded_by IS NULL ORDER BY created_at DESC"
        ))?;
        let rows = stmt.query_map(params![scope], memory_from_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Mark `old` as superseded by `new` (MEM-09). The old row is kept for history.
    pub fn supersede_memory(&self, old: MemoryId, new: MemoryId) -> Result<()> {
        self.conn.execute(
            "UPDATE memory SET superseded_by=?1 WHERE id=?2",
            params![new.to_string(), old.to_string()],
        )?;
        Ok(())
    }

    /// Hard-delete a memory and everything it superseded (DB-06). Older facts
    /// that were replaced by it are removed too, so forgetting a fact leaves no
    /// trace of it. The recursive CTE walks the whole supersession chain in one
    /// statement, which keeps the foreign key `superseded_by` satisfied. The
    /// FTS triggers remove the index entries.
    pub fn forget_memory(&self, id: MemoryId) -> Result<()> {
        self.conn.execute(
            "WITH RECURSIVE chain(id) AS (
                 SELECT id FROM memory WHERE id = ?1
                 UNION
                 SELECT m.id FROM memory m JOIN chain c ON m.superseded_by = c.id
             )
             DELETE FROM memory WHERE id IN (SELECT id FROM chain)",
            params![id.to_string()],
        )?;
        Ok(())
    }

    pub fn record_memory_use(&self, id: MemoryId) -> Result<()> {
        self.conn.execute(
            "UPDATE memory SET use_count=use_count+1, last_used_at=?1 WHERE id=?2",
            params![ts(), id.to_string()],
        )?;
        Ok(())
    }

    pub fn create_decision(&self, d: &DecisionRow) -> Result<()> {
        self.conn.execute(
            "INSERT INTO decision(id,project_id,topic,choice,status,reason,created_at) VALUES(?1,?2,?3,?4,?5,?6,?7)",
            params![
                d.id.to_string(),
                d.project_id.map(|p| p.to_string()),
                d.topic,
                d.choice,
                d.status,
                d.reason,
                d.created_at
            ],
        )?;
        Ok(())
    }

    pub fn list_decisions(&self, project: Option<ProjectId>) -> Result<Vec<DecisionRow>> {
        const COLS: &str = "id,project_id,topic,choice,status,reason,created_at";
        let rows = match project {
            Some(p) => {
                let mut stmt = self.conn.prepare(&format!(
                    "SELECT {COLS} FROM decision WHERE project_id=?1 ORDER BY created_at DESC"
                ))?;
                let v = stmt.query_map(params![p.to_string()], decision_from_row)?;
                v.collect::<rusqlite::Result<Vec<_>>>()?
            }
            None => {
                let mut stmt = self.conn.prepare(&format!(
                    "SELECT {COLS} FROM decision ORDER BY created_at DESC"
                ))?;
                let v = stmt.query_map([], decision_from_row)?;
                v.collect::<rusqlite::Result<Vec<_>>>()?
            }
        };
        Ok(rows)
    }
}

// ---- Devices ----------------------------------------------------------------

impl Store {
    pub fn upsert_device(&self, d: &DeviceRow) -> Result<()> {
        self.conn.execute(
            "INSERT INTO device(id,name,public_key,scopes,paired_at,last_seen_at,revoked_at)
             VALUES(?1,?2,?3,?4,?5,NULL,NULL)
             ON CONFLICT(public_key) DO UPDATE SET name=excluded.name, scopes=excluded.scopes",
            params![d.id.to_string(), d.name, d.public_key, d.scopes, d.paired_at],
        )?;
        Ok(())
    }

    pub fn revoke_device(&self, public_key: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE device SET revoked_at=?1 WHERE public_key=?2",
            params![ts(), public_key],
        )?;
        Ok(())
    }

    pub fn list_devices(&self) -> Result<Vec<DeviceRow>> {
        let mut stmt = self.conn.prepare(
            "SELECT id,name,public_key,scopes,paired_at,last_seen_at,revoked_at FROM device ORDER BY paired_at DESC",
        )?;
        let rows = stmt.query_map([], device_from_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }
}

// ---- Row types --------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct ProjectRow {
    pub id: ProjectId,
    pub name: String,
    pub root_path: Option<String>,
    pub instructions: String,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone)]
pub struct SessionRow {
    pub id: SessionId,
    pub project_id: Option<ProjectId>,
    pub mode: Mode,
    pub title: String,
    pub parent_id: Option<SessionId>,
    pub fork_point: Option<String>,
    pub status: String,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone)]
pub struct MessageRow {
    pub id: MessageId,
    pub session_id: SessionId,
    pub seq: i64,
    pub role: Role,
    pub created_at: i64,
}

#[derive(Debug, Clone)]
pub struct BlockRow {
    pub id: BlockId,
    pub message_id: MessageId,
    pub idx: i64,
    pub kind: String,
    pub body: String,
    /// Reference to a large-output blob (`data/blobs/<blake3>`), if spilled.
    pub full_ref: Option<String>,
    pub token_est: i64,
}

#[derive(Debug, Clone)]
pub struct RunRow {
    pub id: RunId,
    pub session_id: SessionId,
    pub state: String,
    pub goal: Option<String>,
    pub plan: Option<String>,
    pub evidence: Option<String>,
    pub started_at: i64,
}

#[derive(Debug, Clone)]
pub struct ApprovalRow {
    pub id: ApprovalId,
    pub run_id: RunId,
    pub tool: String,
    pub summary: String,
    pub detail: String,
    pub risk: Risk,
    pub state: String,
    pub decided_by: Option<String>,
    pub created_at: i64,
    pub decided_at: Option<i64>,
    pub expires_at: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct CheckpointRow {
    pub id: CheckpointId,
    pub run_id: RunId,
    pub kind: String,
    pub reference: String,
    pub created_at: i64,
}

#[derive(Debug, Clone)]
pub struct UsageRow {
    pub id: UsageId,
    pub run_id: Option<RunId>,
    pub provider: String,
    pub model: String,
    pub input_tokens: u32,
    pub cache_write: u32,
    pub cache_read: u32,
    pub output_tokens: u32,
    pub cost_micros: Option<i64>,
    pub estimated: bool,
    pub created_at: i64,
}

#[derive(Debug, Clone)]
pub struct MemoryRow {
    pub id: MemoryId,
    /// `global`, `project` or `session`.
    pub scope: String,
    pub project_id: Option<ProjectId>,
    pub session_id: Option<SessionId>,
    pub subject: String,
    pub fact: String,
    pub origin: String,
    pub source_msg: Option<MessageId>,
    pub model: Option<String>,
    pub confidence: String,
    pub superseded_by: Option<MemoryId>,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
    pub use_count: i64,
    pub pinned: i64,
}

#[derive(Debug, Clone)]
pub struct DecisionRow {
    pub id: DecisionId,
    pub project_id: Option<ProjectId>,
    pub topic: String,
    pub choice: String,
    pub status: String,
    pub reason: Option<String>,
    pub created_at: i64,
}

#[derive(Debug, Clone)]
pub struct DeviceRow {
    pub id: DeviceId,
    pub name: String,
    pub public_key: String,
    pub scopes: String,
    pub paired_at: i64,
    pub last_seen_at: Option<i64>,
    pub revoked_at: Option<i64>,
}

// ---- Row mappers ------------------------------------------------------------

/// Parse a stored id. A malformed id in the database is reported as a
/// conversion error rather than a panic.
fn parse_id<T: FromStr>(r: &rusqlite::Row, i: usize) -> rusqlite::Result<T>
where
    T::Err: std::error::Error + Send + Sync + 'static,
{
    let s: String = r.get(i)?;
    s.parse::<T>()
        .map_err(|e| rusqlite::Error::FromSqlConversionFailure(i, rusqlite::types::Type::Text, Box::new(e)))
}

fn parse_opt_id<T: FromStr>(r: &rusqlite::Row, i: usize) -> rusqlite::Result<Option<T>>
where
    T::Err: std::error::Error + Send + Sync + 'static,
{
    let s: Option<String> = r.get(i)?;
    match s {
        None => Ok(None),
        Some(s) => s
            .parse::<T>()
            .map(Some)
            .map_err(|e| rusqlite::Error::FromSqlConversionFailure(i, rusqlite::types::Type::Text, Box::new(e))),
    }
}

fn project_from_row(r: &rusqlite::Row) -> rusqlite::Result<ProjectRow> {
    Ok(ProjectRow {
        id: parse_id(r, 0)?,
        name: r.get(1)?,
        root_path: r.get(2)?,
        instructions: r.get(3)?,
        created_at: r.get(4)?,
        updated_at: r.get(5)?,
    })
}

fn session_from_row(r: &rusqlite::Row) -> rusqlite::Result<SessionRow> {
    Ok(SessionRow {
        id: parse_id(r, 0)?,
        project_id: parse_opt_id(r, 1)?,
        mode: mode_from_str(&r.get::<_, String>(2)?),
        title: r.get(3)?,
        parent_id: parse_opt_id(r, 4)?,
        fork_point: r.get(5)?,
        status: r.get(6)?,
        created_at: r.get(7)?,
        updated_at: r.get(8)?,
    })
}

fn message_from_row(r: &rusqlite::Row) -> rusqlite::Result<MessageRow> {
    Ok(MessageRow {
        id: parse_id(r, 0)?,
        session_id: parse_id(r, 1)?,
        seq: r.get(2)?,
        role: role_from_str(&r.get::<_, String>(3)?),
        created_at: r.get(4)?,
    })
}

fn block_from_row(r: &rusqlite::Row) -> rusqlite::Result<BlockRow> {
    Ok(BlockRow {
        id: parse_id(r, 0)?,
        message_id: parse_id(r, 1)?,
        idx: r.get(2)?,
        kind: r.get(3)?,
        body: r.get(4)?,
        full_ref: r.get(5)?,
        token_est: r.get(6)?,
    })
}

fn approval_from_row(r: &rusqlite::Row) -> rusqlite::Result<ApprovalRow> {
    Ok(ApprovalRow {
        id: parse_id(r, 0)?,
        run_id: parse_id(r, 1)?,
        tool: r.get(2)?,
        summary: r.get(3)?,
        detail: r.get(4)?,
        risk: risk_from_str(&r.get::<_, String>(5)?),
        state: r.get(6)?,
        decided_by: r.get(7)?,
        created_at: r.get(8)?,
        decided_at: r.get(9)?,
        expires_at: r.get(10)?,
    })
}

fn checkpoint_from_row(r: &rusqlite::Row) -> rusqlite::Result<CheckpointRow> {
    Ok(CheckpointRow {
        id: parse_id(r, 0)?,
        run_id: parse_id(r, 1)?,
        kind: r.get(2)?,
        reference: r.get(3)?,
        created_at: r.get(4)?,
    })
}

fn memory_from_row(r: &rusqlite::Row) -> rusqlite::Result<MemoryRow> {
    Ok(MemoryRow {
        id: parse_id(r, 0)?,
        scope: r.get(1)?,
        project_id: parse_opt_id(r, 2)?,
        session_id: parse_opt_id(r, 3)?,
        subject: r.get(4)?,
        fact: r.get(5)?,
        origin: r.get(6)?,
        source_msg: parse_opt_id(r, 7)?,
        model: r.get(8)?,
        confidence: r.get(9)?,
        superseded_by: parse_opt_id(r, 10)?,
        created_at: r.get(11)?,
        last_used_at: r.get(12)?,
        use_count: r.get(13)?,
        pinned: r.get(14)?,
    })
}

fn decision_from_row(r: &rusqlite::Row) -> rusqlite::Result<DecisionRow> {
    Ok(DecisionRow {
        id: parse_id(r, 0)?,
        project_id: parse_opt_id(r, 1)?,
        topic: r.get(2)?,
        choice: r.get(3)?,
        status: r.get(4)?,
        reason: r.get(5)?,
        created_at: r.get(6)?,
    })
}

fn device_from_row(r: &rusqlite::Row) -> rusqlite::Result<DeviceRow> {
    Ok(DeviceRow {
        id: parse_id(r, 0)?,
        name: r.get(1)?,
        public_key: r.get(2)?,
        scopes: r.get(3)?,
        paired_at: r.get(4)?,
        last_seen_at: r.get(5)?,
        revoked_at: r.get(6)?,
    })
}

fn mode_from_str(s: &str) -> Mode {
    match s {
        "code" => Mode::Code,
        _ => Mode::Chat,
    }
}

fn role_str(r: Role) -> &'static str {
    match r {
        Role::User => "user",
        Role::Assistant => "assistant",
        Role::Tool => "tool",
        Role::System => "system",
    }
}

fn role_from_str(s: &str) -> Role {
    match s {
        "assistant" => Role::Assistant,
        "tool" => Role::Tool,
        "system" => Role::System,
        _ => Role::User,
    }
}

fn risk_from_str(s: &str) -> Risk {
    match s {
        "write" => Risk::Write,
        "execute" => Risk::Execute,
        "destructive" => Risk::Destructive,
        "outbound" => Risk::Outbound,
        "secret" => Risk::Secret,
        _ => Risk::Read,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(name: &str) -> ProjectRow {
        ProjectRow {
            id: ProjectId::new(),
            name: name.to_string(),
            root_path: None,
            instructions: String::new(),
            created_at: ts(),
            updated_at: ts(),
        }
    }

    fn session(project_id: Option<ProjectId>) -> SessionRow {
        SessionRow {
            id: SessionId::new(),
            project_id,
            mode: Mode::Chat,
            title: "t".into(),
            parent_id: None,
            fork_point: None,
            status: "idle".into(),
            created_at: ts(),
            updated_at: ts(),
        }
    }

    // DB-01: a fresh database migrates to the latest version.
    #[test]
    fn fresh_db_reaches_latest_version() {
        let s = Store::open_memory().unwrap();
        assert_eq!(s.schema_version().unwrap(), MIGRATIONS.len());
    }

    // DB-01: opening again is a no-op (no re-applied migrations).
    #[test]
    fn migrations_are_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.db");
        {
            Store::open(&path).unwrap();
        }
        let s = Store::open(&path).unwrap();
        assert_eq!(s.schema_version().unwrap(), MIGRATIONS.len());
    }

    #[test]
    fn project_roundtrip() {
        let s = Store::open_memory().unwrap();
        let p = project("alpha");
        s.create_project(&p).unwrap();
        let got = s.get_project(p.id).unwrap();
        assert_eq!(got.name, "alpha");
        assert_eq!(s.list_projects().unwrap().len(), 1);
    }

    // DB-03: block insert is indexed by FTS5 and found by search.
    #[test]
    fn block_fts_finds_inserted_text() {
        let s = Store::open_memory().unwrap();
        let sess = session(None);
        s.create_session(&sess).unwrap();
        let msg = MessageRow {
            id: MessageId::new(),
            session_id: sess.id,
            seq: s.next_message_seq(sess.id).unwrap(),
            role: Role::User,
            created_at: ts(),
        };
        s.create_message(&msg).unwrap();
        s.add_block(&BlockRow {
            id: BlockId::new(),
            message_id: msg.id,
            idx: 0,
            kind: "text".into(),
            body: "the quick brown fox".into(),
            full_ref: None,
            token_est: 5,
        })
        .unwrap();
        let hits = s.search_blocks("brown", 10).unwrap();
        assert_eq!(hits.len(), 1);
        let found = s.list_sessions(Some("fox")).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, sess.id);
    }

    #[test]
    fn message_seq_increments() {
        let s = Store::open_memory().unwrap();
        let sess = session(None);
        s.create_session(&sess).unwrap();
        assert_eq!(s.next_message_seq(sess.id).unwrap(), 1);
        s.create_message(&MessageRow {
            id: MessageId::new(),
            session_id: sess.id,
            seq: 1,
            role: Role::User,
            created_at: ts(),
        })
        .unwrap();
        assert_eq!(s.next_message_seq(sess.id).unwrap(), 2);
    }

    // MEM-09 / DB-06: superseded memories are hidden from search; forget removes.
    #[test]
    fn memory_supersede_and_forget() {
        let s = Store::open_memory().unwrap();
        let mk = |fact: &str| MemoryRow {
            id: MemoryId::new(),
            scope: "global".into(),
            project_id: None,
            session_id: None,
            subject: "editor".into(),
            fact: fact.into(),
            origin: "user".into(),
            source_msg: None,
            model: None,
            confidence: "stated".into(),
            superseded_by: None,
            created_at: ts(),
            last_used_at: None,
            use_count: 0,
            pinned: 0,
        };
        let old = mk("uses vim");
        let new = mk("uses helix");
        s.create_memory(&old).unwrap();
        s.create_memory(&new).unwrap();
        s.supersede_memory(old.id, new.id).unwrap();
        let hits = s.search_memory("editor", Some("global"), 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].fact, "uses helix");
        s.forget_memory(new.id).unwrap();
        assert!(s.search_memory("helix", None, 10).unwrap().is_empty());
        // Forgetting the newer fact also erases the older one it replaced.
        assert!(s.search_memory("vim", None, 10).unwrap().is_empty());
    }

    #[test]
    fn derive_title_limits_length() {
        assert_eq!(derive_title(""), "New chat");
        assert_eq!(derive_title("hello\nworld"), "hello");
        assert_eq!(derive_title(&"x".repeat(200)).chars().count(), 80);
    }
}
