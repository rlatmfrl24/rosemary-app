CREATE TABLE quick_series_hints(
 file_id TEXT PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
 native_stamp TEXT NOT NULL, name TEXT NOT NULL, position INTEGER CHECK(position BETWEEN 0 AND 99999),
 evidence TEXT NOT NULL
);
CREATE INDEX archive_pages_by_hash ON archive_pages(sha256,file_id);
ALTER TABLE quick_pair_evidence ADD COLUMN evidence TEXT;
