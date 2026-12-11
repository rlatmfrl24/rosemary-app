CREATE TABLE new_archive_deletions (
    file_id TEXT PRIMARY KEY NOT NULL REFERENCES files(id),
    source_path TEXT NOT NULL,
    source_key TEXT NOT NULL,
    original_key TEXT NOT NULL,
    root_path TEXT NOT NULL,
    parent_stamp TEXT NOT NULL,
    source_stamp TEXT NOT NULL,
    fingerprint TEXT NOT NULL CHECK(length(fingerprint) = 64),
    nonce TEXT NOT NULL CHECK(length(nonce) = 32),
    sha256 TEXT NOT NULL CHECK(length(sha256) = 64),
    staged_stamp TEXT,
    completed_at TEXT
);
CREATE INDEX new_archive_deletions_by_source ON new_archive_deletions(source_key);
CREATE INDEX new_archive_deletions_by_original ON new_archive_deletions(original_key);
