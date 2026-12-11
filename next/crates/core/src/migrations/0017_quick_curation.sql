CREATE TABLE quick_curation_previews (
    token TEXT PRIMARY KEY NOT NULL,
    candidate_id TEXT NOT NULL UNIQUE,
    revision INTEGER NOT NULL,
    preview_json TEXT NOT NULL CHECK(json_valid(preview_json)),
    binding_json TEXT NOT NULL CHECK(json_valid(binding_json))
);

CREATE TABLE quick_curation_operations (
    candidate_id TEXT PRIMARY KEY NOT NULL,
    candidate_json TEXT NOT NULL CHECK(json_valid(candidate_json)),
    kind TEXT NOT NULL CHECK(kind IN ('revision','series','duplicate','metadata')),
    state TEXT NOT NULL CHECK(state IN ('held','running','done')),
    token TEXT NOT NULL,
    action_json TEXT CHECK(json_valid(action_json)),
    checkout_json TEXT CHECK(json_valid(checkout_json)),
    error TEXT,
    updated_at TEXT NOT NULL DEFAULT(strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE INDEX quick_curation_queue ON quick_curation_operations(kind,state,updated_at);

CREATE TABLE quick_curation_file_locks (
    file_id TEXT PRIMARY KEY NOT NULL REFERENCES files(id),
    candidate_id TEXT NOT NULL REFERENCES quick_curation_operations(candidate_id)
);
CREATE INDEX quick_files_by_candidate ON quick_curation_file_locks(candidate_id);
CREATE TABLE quick_pair_evidence (
    a TEXT NOT NULL REFERENCES files(id),
    b TEXT NOT NULL REFERENCES files(id),
    a_stamp TEXT NOT NULL,
    b_stamp TEXT NOT NULL,
    kind TEXT NOT NULL CHECK(kind IN ('duplicate','revision')),
    PRIMARY KEY(a,b),
    CHECK(a<b)
);

CREATE TABLE edition_tag_overrides (edition_id TEXT PRIMARY KEY NOT NULL REFERENCES editions(id));
CREATE TABLE quick_title_search (
    work_id TEXT PRIMARY KEY NOT NULL REFERENCES works(id),
    title_key TEXT NOT NULL
);
CREATE TABLE edition_manual_tags (
    edition_id TEXT NOT NULL REFERENCES edition_tag_overrides(edition_id) ON DELETE CASCADE,
    namespace TEXT NOT NULL,
    value TEXT NOT NULL,
    PRIMARY KEY(edition_id,namespace,value)
);
CREATE VIEW visible_edition_tags AS
 SELECT edition_id,namespace,value FROM edition_manual_tags
 UNION ALL
 SELECT edition_id,namespace,value FROM edition_tags
 WHERE edition_id NOT IN (SELECT edition_id FROM edition_tag_overrides);

CREATE INDEX quick_files_by_edition ON files(edition_id,file_state,id);
CREATE INDEX quick_manifest_digest ON file_manifests(digest);
ALTER TABLE retention_batches ADD COLUMN quick_curation INTEGER NOT NULL DEFAULT 0;
