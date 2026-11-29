-- Linkly AI 1.5.0 macOS 本机库，2026-11-17 只读提取。
-- 来源为 data/app.db 的 sqlite_schema，保留其中原有 SQL 注释。
-- SQLite 自动索引由主键和唯一约束派生，sqlite_schema 不保存独立建索引 SQL。
-- 本文件包含引擎内部表和 libSQL 专用向量索引，用于查阅结构。

CREATE TABLE app_meta (
  key   TEXT PRIMARY KEY,
  value TEXT NOT NULL
);

CREATE TABLE chat_messages (
  id          TEXT    PRIMARY KEY,                 -- UUID v4
  session_id  TEXT    NOT NULL REFERENCES chat_sessions(id) ON DELETE CASCADE,
  role        TEXT    NOT NULL,                    -- 'user' | 'assistant'
  parts       TEXT    NOT NULL,                    -- JSON array of MessagePart
  model_ref   TEXT,                                -- ModelRef string; assistant only — which provider+model actually produced it
  usage       TEXT,                                -- JSON: {"input_tokens","output_tokens","cost_usd"} (nullable)
  created_at  INTEGER NOT NULL                     -- Unix ms
, stop_reason TEXT);

CREATE TABLE chat_sessions (
  id          TEXT    PRIMARY KEY,                 -- UUID v4
  title       TEXT,                                 -- auto-generated after first reply (nullable until then)
  model_ref   TEXT    NOT NULL,                     -- AI SDK style ModelRef string: "{provider_id}>{model_id}" (e.g. "linkly>anthropic/claude-sonnet-4.6")
  created_at  INTEGER NOT NULL,                     -- Unix ms
  updated_at  INTEGER NOT NULL                      -- Unix ms; used for sort + date grouping
);

CREATE TABLE document_embeddings (
  document_id INTEGER PRIMARY KEY REFERENCES documents(id) ON DELETE CASCADE,
  embedding   F32_BLOB(1024) NOT NULL
, model TEXT);

CREATE TABLE document_long_tasks (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    doc_id      INTEGER NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    kind        TEXT    NOT NULL,
    status      TEXT    NOT NULL DEFAULT 'pending',
    attempts    INTEGER NOT NULL DEFAULT 0,
    retry_at    INTEGER,
    error       TEXT,
    extra       TEXT,
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL,
    UNIQUE (doc_id, kind)
);

CREATE TABLE document_tags (
    document_id INTEGER NOT NULL REFERENCES documents(id) ON DELETE CASCADE,
    tag_id      INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
    PRIMARY KEY (document_id, tag_id)
);

CREATE TABLE documents (
  id                   INTEGER PRIMARY KEY AUTOINCREMENT,
  path                 TEXT    NOT NULL UNIQUE,
  doc_type             TEXT    NOT NULL,
  size_bytes           INTEGER NOT NULL,
  modified_at          INTEGER NOT NULL,
  created_at_fs        INTEGER,
  title                TEXT,
  author               TEXT,
  word_count           INTEGER,
  abstract             TEXT,
  brief                INTEGER NOT NULL DEFAULT 0,
  language             TEXT,
  keywords             TEXT,
  outline              TEXT,
  outline_quality      TEXT    NOT NULL DEFAULT 'none',
  total_lines          INTEGER,
  bm25_indexed_at      INTEGER,
  embedding_indexed_at INTEGER,
  created_at           INTEGER NOT NULL,
  updated_at           INTEGER NOT NULL
, content_hash TEXT, extract_truncated INTEGER NOT NULL DEFAULT 0, retry_at INTEGER, duration_ms INTEGER, skip_reason TEXT, origin_hash TEXT, extend TEXT, filename_indexed_at INTEGER);

CREATE TABLE idx_embeddings_vector_shadow (index_key  INTEGER , data BLOB, PRIMARY KEY (index_key));

CREATE TABLE libraries (
  id             TEXT    PRIMARY KEY,               -- UUID
  name           TEXT    NOT NULL UNIQUE,            -- slug 格式（小写字母、数字、连字符）
  title          TEXT,                               -- 显示标题（预留，暂不使用）
  description    TEXT,
  source         TEXT    NOT NULL DEFAULT 'local',   -- "local" | "zotero" | ...
  source_config  TEXT    NOT NULL DEFAULT '{"type":"local"}',
  created_at       INTEGER NOT NULL,                   -- Unix ms
  updated_at       INTEGER NOT NULL,                   -- Unix ms
  cloud_pushed_at  INTEGER                             -- 最近一次成功推送到云端的时间 Unix ms
);

CREATE TABLE library_cloud_bindings (
  local_library_id      TEXT    NOT NULL PRIMARY KEY
                                REFERENCES libraries(id) ON DELETE CASCADE,
  cloud_library_id      TEXT    NOT NULL,
  source_id             TEXT    NOT NULL,
  cloud_owner_username  TEXT    NOT NULL,
  cloud_slug            TEXT    NOT NULL,
  last_pushed_at        INTEGER,                  -- Unix ms; NULL until first push completes (CR2-008)
  created_at            INTEGER NOT NULL,
  updated_at            INTEGER NOT NULL, auto_sync_enabled INTEGER NOT NULL DEFAULT 0,
  UNIQUE (cloud_library_id)
);

CREATE TABLE library_folders (
  id              TEXT    PRIMARY KEY,              -- UUID
  library_id      TEXT    NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
  path            TEXT    NOT NULL,                 -- 绝对路径（不含 local:// 前缀）
  path_hash       TEXT    NOT NULL,                 -- SHA-256(规范化后的 path) 前 8 位 hex
  doc_count       INTEGER NOT NULL DEFAULT 0,       -- 缓存：该文件夹下的文档数
  total_size      INTEGER NOT NULL DEFAULT 0,       -- 缓存：该文件夹下文档总大小（bytes）
  last_scanned_at INTEGER,                          -- 最近一次扫描完成时间（Unix ms）
  created_at      INTEGER NOT NULL,
  UNIQUE(library_id, path)
);

CREATE TABLE library_push_log (
  id           INTEGER PRIMARY KEY AUTOINCREMENT,
  library_id   TEXT    NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
  started_at   INTEGER NOT NULL,                   -- Unix ms
  completed_at INTEGER,                            -- Unix ms
  status       TEXT    NOT NULL DEFAULT 'in_progress',  -- 'in_progress' | 'success' | 'failed'
  error        TEXT,
  docs_total   INTEGER NOT NULL DEFAULT 0,
  docs_created INTEGER NOT NULL DEFAULT 0,
  docs_deleted INTEGER NOT NULL DEFAULT 0,
  docs_skipped INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE library_sources (
    id                 TEXT    PRIMARY KEY,
    library_id         TEXT    NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    source_type        TEXT    NOT NULL,
    config_json        TEXT    NOT NULL,
    config_fingerprint TEXT    NOT NULL,
    created_at         INTEGER NOT NULL,
    updated_at         INTEGER NOT NULL,
    UNIQUE (library_id, source_type, config_fingerprint)
);

CREATE TABLE libsql_vector_meta_shadow ( name TEXT PRIMARY KEY, metadata BLOB ) WITHOUT ROWID;

CREATE TABLE schema_migrations (filename TEXT PRIMARY KEY, version INTEGER NOT NULL);

CREATE TABLE sqlite_sequence(name,seq);

CREATE TABLE tags (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    name        TEXT    NOT NULL UNIQUE,
    created_at  INTEGER NOT NULL,
    usage_count INTEGER NOT NULL DEFAULT 0
);

CREATE INDEX idx_chat_messages_session
  ON chat_messages(session_id, created_at);

CREATE INDEX idx_chat_sessions_updated
  ON chat_sessions(updated_at DESC);

CREATE INDEX idx_document_tags_tag_id ON document_tags (tag_id);

CREATE INDEX idx_documents_bm25_status      ON documents(bm25_indexed_at);

CREATE INDEX idx_documents_brief            ON documents(brief);

CREATE INDEX idx_documents_doc_type         ON documents(doc_type);

CREATE INDEX idx_documents_embedding_status ON documents(embedding_indexed_at);

CREATE INDEX idx_documents_filename_status ON documents(filename_indexed_at);

CREATE INDEX idx_documents_modified_at      ON documents(modified_at);

CREATE INDEX idx_documents_origin_hash ON documents(origin_hash);

CREATE INDEX idx_documents_skip_reason
  ON documents(skip_reason) WHERE skip_reason IS NOT NULL;

CREATE INDEX idx_embeddings_vector ON document_embeddings(libsql_vector_idx(embedding, 'metric=cosine', 'compress_neighbors=float1bit'));

CREATE INDEX idx_embeddings_vector_shadow_idx ON idx_embeddings_vector_shadow (index_key);

CREATE INDEX idx_library_cloud_bindings_cloud
  ON library_cloud_bindings(cloud_library_id);

CREATE INDEX idx_library_folders_path
  ON library_folders(path);

CREATE INDEX idx_library_sources_library ON library_sources (library_id);

CREATE INDEX idx_long_tasks_status ON document_long_tasks (status, kind);

CREATE INDEX idx_long_tasks_status_updated ON document_long_tasks (status, updated_at);

CREATE INDEX idx_push_log_library
  ON library_push_log(library_id, started_at DESC);
