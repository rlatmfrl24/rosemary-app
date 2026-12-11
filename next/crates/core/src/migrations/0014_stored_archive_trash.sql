CREATE TABLE stored_archive_trash (
    file_id TEXT PRIMARY KEY NOT NULL REFERENCES files(id),
    operation_id TEXT NOT NULL UNIQUE CHECK(length(operation_id)=32),
    original_path TEXT NOT NULL,
    original_key TEXT NOT NULL,
    former_key TEXT NOT NULL,
    root_path TEXT NOT NULL,
    original_parent_stamp TEXT NOT NULL,
    trash_parent_stamp TEXT NOT NULL,
    original_stamp TEXT NOT NULL,
    sha256 TEXT NOT NULL CHECK(length(sha256)=64),
    confirmation TEXT NOT NULL CHECK(length(confirmation)=64),
    phase TEXT NOT NULL CHECK(phase IN ('moving','held','restoring','purging','restored','purged')),
    delete_now INTEGER NOT NULL CHECK(delete_now IN (0,1)),
    staged_stamp TEXT,
    moved_at INTEGER,
    expires_at INTEGER,
    paused INTEGER NOT NULL DEFAULT 0 CHECK(paused IN (0,1)),
    removal_started INTEGER NOT NULL DEFAULT 0 CHECK(removal_started IN (0,1)),
    problem TEXT
);
CREATE INDEX stored_trash_expiry ON stored_archive_trash(phase,paused,expires_at);
CREATE INDEX stored_trash_original ON stored_archive_trash(original_key);
CREATE INDEX stored_trash_former ON stored_archive_trash(former_key);
