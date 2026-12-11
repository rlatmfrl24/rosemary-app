CREATE TABLE catalog_meta (
    id INTEGER PRIMARY KEY CHECK(id=1),
    catalog_id TEXT NOT NULL UNIQUE DEFAULT(lower(hex(randomblob(16)))),
    created_at TEXT NOT NULL DEFAULT(strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
INSERT INTO catalog_meta(id) VALUES(1);

CREATE TABLE works (
    id TEXT PRIMARY KEY NOT NULL DEFAULT(lower(hex(randomblob(16)))),
    display_title TEXT NOT NULL,
    manual_title TEXT
);
CREATE TABLE editions (
    id TEXT PRIMARY KEY NOT NULL DEFAULT(lower(hex(randomblob(16)))),
    work_id TEXT NOT NULL REFERENCES works(id),
    language TEXT
);
CREATE TABLE files (
    id TEXT PRIMARY KEY NOT NULL DEFAULT(lower(hex(randomblob(16)))),
    edition_id TEXT NOT NULL REFERENCES editions(id),
    current_path TEXT NOT NULL,
    path_key TEXT NOT NULL UNIQUE,
    original_path TEXT,
    sha256 TEXT CHECK(sha256 IS NULL OR length(sha256)=64),
    verification_state TEXT NOT NULL DEFAULT 'unverified'
);
CREATE TABLE source_galleries (
    provider TEXT NOT NULL CHECK(provider IN ('e-hentai','hitomi')),
    native_id TEXT NOT NULL CHECK(length(native_id)>0),
    token TEXT,
    original_title TEXT,
    japanese_title TEXT,
    metadata_json TEXT NOT NULL CHECK(json_valid(metadata_json)),
    PRIMARY KEY(provider,native_id)
);
CREATE TABLE edition_sources (
    edition_id TEXT NOT NULL REFERENCES editions(id),
    provider TEXT NOT NULL,
    native_id TEXT NOT NULL,
    PRIMARY KEY(edition_id,provider,native_id),
    FOREIGN KEY(provider,native_id) REFERENCES source_galleries(provider,native_id)
);
CREATE INDEX editions_by_work ON editions(work_id);
CREATE INDEX files_by_edition ON files(edition_id);
