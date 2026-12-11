ALTER TABLE edition_sources ADD COLUMN origin TEXT NOT NULL DEFAULT 'manual';
CREATE TABLE legacy_imports (
 id TEXT PRIMARY KEY, profile_key TEXT NOT NULL, profile_dir TEXT NOT NULL,
 snapshot_path TEXT NOT NULL, snapshot_hash TEXT NOT NULL,
 settings_json TEXT NOT NULL, retention_json TEXT NOT NULL,
 state TEXT NOT NULL DEFAULT 'prepared', preview_json TEXT NOT NULL, report_json TEXT,
 created_at TEXT NOT NULL DEFAULT(strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE TABLE legacy_bindings (
 profile_key TEXT NOT NULL, path_key TEXT NOT NULL, file_id TEXT NOT NULL REFERENCES files(id),
 source_stamp TEXT NOT NULL, record_json TEXT NOT NULL, source_json TEXT, review_json TEXT,
 source_observed_at TEXT NOT NULL, import_id TEXT NOT NULL REFERENCES legacy_imports(id),
 PRIMARY KEY(profile_key,path_key)
);
CREATE INDEX bindings_by_file ON legacy_bindings(file_id);
CREATE TABLE file_path_history (
 id INTEGER PRIMARY KEY, file_id TEXT NOT NULL REFERENCES files(id),
 previous_path TEXT NOT NULL, current_path TEXT NOT NULL,
 import_id TEXT NOT NULL REFERENCES legacy_imports(id)
);
