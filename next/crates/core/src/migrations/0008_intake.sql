CREATE TABLE intake_runs (
 id TEXT PRIMARY KEY, stop_url TEXT NOT NULL, head_url TEXT, next_cursor TEXT,
 state TEXT NOT NULL CHECK(state IN ('collecting','complete','blocked','stopped')),
 pages INTEGER NOT NULL DEFAULT 0, error TEXT,
 created_at TEXT NOT NULL DEFAULT(strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE UNIQUE INDEX one_intake_run ON intake_runs((1)) WHERE state IN ('collecting','blocked');
CREATE TABLE intake_pages (run_id TEXT NOT NULL REFERENCES intake_runs(id),cursor TEXT NOT NULL,PRIMARY KEY(run_id,cursor));
CREATE TABLE intake_items (
 source_key TEXT PRIMARY KEY, gid TEXT NOT NULL, token TEXT NOT NULL, url TEXT NOT NULL,
 title TEXT NOT NULL, metadata_json TEXT NOT NULL CHECK(json_valid(metadata_json)),
 run_id TEXT NOT NULL REFERENCES intake_runs(id), priority INTEGER NOT NULL DEFAULT 0,
 state TEXT NOT NULL DEFAULT 'pending' CHECK(state IN ('pending','excluded','existing','conflict','submitting','unknown','sent','downloading','engine_failed','output_needed','ready')),
 reason TEXT, engine_uid TEXT, engine_json TEXT, file_id TEXT REFERENCES files(id),
 created_at TEXT NOT NULL DEFAULT(strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE INDEX intake_queue ON intake_items(state,priority,source_key);
