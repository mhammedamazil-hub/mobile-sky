//! Forward-only schema migrations (DB-01). Each string is applied once, in
//! order, inside a transaction. The FTS5 tables are external-content tables
//! kept in sync with triggers (DB-03).

/// Migration 0: the full initial schema.
pub const MIGRATIONS: &[&str] = &[M0];

const M0: &str = r#"
PRAGMA foreign_keys = ON;

CREATE TABLE IF NOT EXISTS project (
  id            TEXT PRIMARY KEY,
  name          TEXT NOT NULL,
  root_path     TEXT,
  instructions  TEXT NOT NULL DEFAULT '',
  created_at    INTEGER NOT NULL,
  updated_at    INTEGER NOT NULL,
  archived_at   INTEGER
);

CREATE TABLE IF NOT EXISTS session (
  id            TEXT PRIMARY KEY,
  project_id    TEXT REFERENCES project(id) ON DELETE CASCADE,
  mode          TEXT NOT NULL CHECK (mode IN ('chat','code')),
  title         TEXT NOT NULL DEFAULT '',
  parent_id     TEXT REFERENCES session(id),
  fork_point    TEXT,
  status        TEXT NOT NULL DEFAULT 'idle',
  created_at    INTEGER NOT NULL,
  updated_at    INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_session_project ON session(project_id);
CREATE INDEX IF NOT EXISTS idx_session_updated ON session(updated_at);

CREATE TABLE IF NOT EXISTS message (
  id            TEXT PRIMARY KEY,
  session_id    TEXT NOT NULL REFERENCES session(id) ON DELETE CASCADE,
  seq           INTEGER NOT NULL,
  role          TEXT NOT NULL CHECK (role IN ('user','assistant','tool','system')),
  created_at    INTEGER NOT NULL,
  UNIQUE (session_id, seq)
);
CREATE INDEX IF NOT EXISTS idx_message_session ON message(session_id, seq);

CREATE TABLE IF NOT EXISTS block (
  id            TEXT PRIMARY KEY,
  message_id    TEXT NOT NULL REFERENCES message(id) ON DELETE CASCADE,
  idx           INTEGER NOT NULL,
  kind          TEXT NOT NULL,
  body          TEXT NOT NULL,
  full_ref      TEXT,
  token_est     INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_block_message ON block(message_id, idx);

CREATE VIRTUAL TABLE IF NOT EXISTS block_fts USING fts5(body, content='block', content_rowid='rowid');
CREATE TRIGGER IF NOT EXISTS block_ai AFTER INSERT ON block BEGIN
  INSERT INTO block_fts(rowid, body) VALUES (new.rowid, new.body);
END;
CREATE TRIGGER IF NOT EXISTS block_ad AFTER DELETE ON block BEGIN
  INSERT INTO block_fts(block_fts, rowid, body) VALUES('delete', old.rowid, old.body);
END;
CREATE TRIGGER IF NOT EXISTS block_au AFTER UPDATE ON block BEGIN
  INSERT INTO block_fts(block_fts, rowid, body) VALUES('delete', old.rowid, old.body);
  INSERT INTO block_fts(rowid, body) VALUES (new.rowid, new.body);
END;

CREATE TABLE IF NOT EXISTS run (
  id            TEXT PRIMARY KEY,
  session_id    TEXT NOT NULL REFERENCES session(id) ON DELETE CASCADE,
  state         TEXT NOT NULL,
  goal          TEXT,
  plan          TEXT,
  evidence      TEXT,
  started_at    INTEGER NOT NULL,
  ended_at      INTEGER,
  stop_reason   TEXT
);
CREATE INDEX IF NOT EXISTS idx_run_session ON run(session_id);

CREATE TABLE IF NOT EXISTS approval (
  id            TEXT PRIMARY KEY,
  run_id        TEXT NOT NULL REFERENCES run(id) ON DELETE CASCADE,
  tool          TEXT NOT NULL,
  summary       TEXT NOT NULL,
  detail        TEXT NOT NULL,
  risk          TEXT NOT NULL,
  state         TEXT NOT NULL DEFAULT 'pending',
  decided_by    TEXT,
  created_at    INTEGER NOT NULL,
  decided_at    INTEGER,
  expires_at    INTEGER
);
CREATE INDEX IF NOT EXISTS idx_approval_run ON approval(run_id);
CREATE INDEX IF NOT EXISTS idx_approval_state ON approval(state);

CREATE TABLE IF NOT EXISTS checkpoint (
  id            TEXT PRIMARY KEY,
  run_id        TEXT NOT NULL REFERENCES run(id) ON DELETE CASCADE,
  kind          TEXT NOT NULL,
  reference     TEXT NOT NULL,
  created_at    INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS memory (
  id            TEXT PRIMARY KEY,
  scope         TEXT NOT NULL CHECK (scope IN ('global','project','session')),
  project_id    TEXT REFERENCES project(id) ON DELETE CASCADE,
  session_id    TEXT REFERENCES session(id) ON DELETE CASCADE,
  subject       TEXT NOT NULL,
  fact          TEXT NOT NULL,
  origin        TEXT NOT NULL,
  source_msg    TEXT,
  model         TEXT,
  confidence    TEXT NOT NULL DEFAULT 'stated',
  superseded_by TEXT REFERENCES memory(id),
  created_at    INTEGER NOT NULL,
  last_used_at  INTEGER,
  use_count     INTEGER NOT NULL DEFAULT 0,
  pinned        INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_memory_scope ON memory(scope);
CREATE INDEX IF NOT EXISTS idx_memory_superseded ON memory(superseded_by);

CREATE VIRTUAL TABLE IF NOT EXISTS memory_fts USING fts5(subject, fact, content='memory', content_rowid='rowid');
CREATE TRIGGER IF NOT EXISTS memory_ai AFTER INSERT ON memory BEGIN
  INSERT INTO memory_fts(rowid, subject, fact) VALUES (new.rowid, new.subject, new.fact);
END;
CREATE TRIGGER IF NOT EXISTS memory_ad AFTER DELETE ON memory BEGIN
  INSERT INTO memory_fts(memory_fts, rowid, subject, fact) VALUES('delete', old.rowid, old.subject, old.fact);
END;
CREATE TRIGGER IF NOT EXISTS memory_au AFTER UPDATE ON memory BEGIN
  INSERT INTO memory_fts(memory_fts, rowid, subject, fact) VALUES('delete', old.rowid, old.subject, old.fact);
  INSERT INTO memory_fts(rowid, subject, fact) VALUES (new.rowid, new.subject, new.fact);
END;

CREATE TABLE IF NOT EXISTS decision (
  id            TEXT PRIMARY KEY,
  project_id    TEXT REFERENCES project(id) ON DELETE CASCADE,
  topic         TEXT NOT NULL,
  choice        TEXT NOT NULL,
  status        TEXT NOT NULL CHECK (status IN ('chosen','rejected','replaced')),
  reason        TEXT,
  created_at    INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS mcp_server (
  id            TEXT PRIMARY KEY,
  name          TEXT NOT NULL UNIQUE,
  transport     TEXT NOT NULL CHECK (transport IN ('stdio','http')),
  command       TEXT,
  args_json     TEXT,
  url           TEXT,
  secret_ref    TEXT,
  enabled       INTEGER NOT NULL DEFAULT 0,
  tools_hash    TEXT
);

CREATE TABLE IF NOT EXISTS device (
  id            TEXT PRIMARY KEY,
  name          TEXT NOT NULL,
  public_key    TEXT NOT NULL UNIQUE,
  scopes        TEXT NOT NULL,
  paired_at     INTEGER NOT NULL,
  last_seen_at  INTEGER,
  revoked_at    INTEGER
);

CREATE TABLE IF NOT EXISTS routine (
  id            TEXT PRIMARY KEY,
  project_id    TEXT REFERENCES project(id) ON DELETE CASCADE,
  name          TEXT NOT NULL,
  trigger_kind  TEXT NOT NULL,
  trigger_spec  TEXT NOT NULL,
  prompt        TEXT NOT NULL,
  permissions   TEXT NOT NULL,
  enabled       INTEGER NOT NULL DEFAULT 0,
  last_run_at   INTEGER
);

CREATE TABLE IF NOT EXISTS usage (
  id             TEXT PRIMARY KEY,
  run_id         TEXT REFERENCES run(id) ON DELETE SET NULL,
  provider       TEXT NOT NULL,
  model          TEXT NOT NULL,
  input_tokens   INTEGER NOT NULL DEFAULT 0,
  cache_write    INTEGER NOT NULL DEFAULT 0,
  cache_read     INTEGER NOT NULL DEFAULT 0,
  output_tokens  INTEGER NOT NULL DEFAULT 0,
  cost_micros    INTEGER,
  estimated      INTEGER NOT NULL DEFAULT 0,
  created_at     INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_usage_run ON usage(run_id);
"#;
