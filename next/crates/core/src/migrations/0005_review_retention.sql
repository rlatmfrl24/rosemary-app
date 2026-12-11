CREATE TABLE file_reviews (
 file_id TEXT PRIMARY KEY REFERENCES files(id),
 decision TEXT NOT NULL CHECK(decision IN ('keep','discard','clear')),
 version INTEGER NOT NULL CHECK(version>0), source_stamp TEXT,
 applied_version INTEGER,
 updated_at TEXT NOT NULL DEFAULT(strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE TABLE review_history (
 file_id TEXT NOT NULL REFERENCES files(id), version INTEGER NOT NULL,
 decision TEXT NOT NULL, source_stamp TEXT,
 created_at TEXT NOT NULL DEFAULT(strftime('%Y-%m-%dT%H:%M:%fZ','now')),
 PRIMARY KEY(file_id,version)
);
CREATE TABLE retention_batches (
 id TEXT PRIMARY KEY, root_path TEXT NOT NULL, root_stamp TEXT NOT NULL,
 state TEXT NOT NULL DEFAULT 'prepared', approved_at TEXT,
 created_at TEXT NOT NULL DEFAULT(strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE TABLE retention_items (
 id TEXT PRIMARY KEY, batch_id TEXT NOT NULL REFERENCES retention_batches(id),
 file_id TEXT NOT NULL REFERENCES files(id), review_version INTEGER NOT NULL,
 source_path TEXT NOT NULL, source_root TEXT NOT NULL, source_stamp TEXT NOT NULL,
 title TEXT NOT NULL, target_path TEXT NOT NULL,
 phase TEXT NOT NULL DEFAULT 'pending', partial_path TEXT, partial_stamp TEXT,
 sha256 TEXT, target_stamp TEXT, error TEXT,
 UNIQUE(batch_id,file_id)
);
CREATE INDEX retention_by_batch ON retention_items(batch_id);
CREATE UNIQUE INDEX one_staged_retention_per_file ON retention_items(file_id) WHERE phase IN ('copied','published');
CREATE TABLE library_managed_files (
 file_id TEXT PRIMARY KEY REFERENCES files(id),
 item_id TEXT NOT NULL REFERENCES retention_items(id),
 original_path TEXT NOT NULL,
 applied_at TEXT NOT NULL DEFAULT(strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
