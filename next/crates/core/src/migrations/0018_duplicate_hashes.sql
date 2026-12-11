CREATE TABLE quick_archive_hashes (
    file_id TEXT PRIMARY KEY NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    stamp TEXT NOT NULL,
    sha256 TEXT NOT NULL CHECK(length(sha256)=64)
);
