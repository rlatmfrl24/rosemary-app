CREATE TABLE catalog_recovery_receipts (
 id TEXT PRIMARY KEY, token TEXT NOT NULL,
 applied_at TEXT NOT NULL DEFAULT(strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
ALTER TABLE retention_items ADD COLUMN resolution TEXT;
CREATE TABLE file_reconnections (
 id INTEGER PRIMARY KEY, recovery_id TEXT NOT NULL, file_id TEXT NOT NULL REFERENCES files(id),
 old_path TEXT NOT NULL,new_path TEXT NOT NULL,old_stamp TEXT,new_stamp TEXT NOT NULL,
 sha256 TEXT,confidence TEXT NOT NULL,
 confirmed_at TEXT NOT NULL DEFAULT(strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE INDEX reconnections_by_file ON file_reconnections(file_id);
