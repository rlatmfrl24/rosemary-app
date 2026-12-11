CREATE TABLE curation_dirty(edition_id TEXT PRIMARY KEY REFERENCES editions(id));
INSERT INTO curation_dirty SELECT id FROM editions;
CREATE TABLE curation_epoch(id INTEGER PRIMARY KEY CHECK(id=1),revision INTEGER NOT NULL);
INSERT INTO curation_epoch VALUES(1,-1);
CREATE TABLE curation_books(edition_id TEXT PRIMARY KEY REFERENCES editions(id),title TEXT NOT NULL,record_json TEXT NOT NULL CHECK(json_valid(record_json)),fingerprint TEXT NOT NULL);
CREATE TABLE curation_titles(edition_id TEXT NOT NULL REFERENCES editions(id),title_key TEXT NOT NULL,family_key TEXT NOT NULL,volume INTEGER,PRIMARY KEY(edition_id,title_key));
CREATE INDEX curation_family ON curation_titles(family_key,edition_id);
CREATE TABLE curation_artists(edition_id TEXT NOT NULL REFERENCES editions(id),name TEXT NOT NULL,artist_key TEXT NOT NULL,PRIMARY KEY(edition_id,artist_key));
CREATE TABLE artist_aliases(alias_key TEXT PRIMARY KEY,target_key TEXT NOT NULL,target_name TEXT NOT NULL);
CREATE TABLE edition_artist_overrides(edition_id TEXT PRIMARY KEY REFERENCES editions(id));
CREATE TABLE edition_manual_artists(edition_id TEXT NOT NULL REFERENCES editions(id),name TEXT NOT NULL,artist_key TEXT NOT NULL,PRIMARY KEY(edition_id,artist_key));
CREATE TABLE book_series(id TEXT PRIMARY KEY,name TEXT NOT NULL,name_key TEXT NOT NULL UNIQUE);
CREATE TABLE series_members(series_id TEXT NOT NULL REFERENCES book_series(id),work_id TEXT NOT NULL REFERENCES works(id),position INTEGER CHECK(position IS NULL OR position BETWEEN 0 AND 99999),PRIMARY KEY(series_id,work_id));
CREATE TABLE edition_groups(edition_id TEXT PRIMARY KEY REFERENCES editions(id),group_id TEXT NOT NULL);
CREATE INDEX editions_in_group ON edition_groups(group_id,edition_id);
CREATE TABLE effective_artists(edition_id TEXT NOT NULL REFERENCES editions(id),artist_key TEXT NOT NULL,name TEXT NOT NULL,PRIMARY KEY(edition_id,artist_key));
CREATE INDEX effective_artist_books ON effective_artists(artist_key,edition_id);
CREATE TABLE effective_series(series_id TEXT NOT NULL REFERENCES book_series(id),edition_id TEXT NOT NULL REFERENCES editions(id),position INTEGER,PRIMARY KEY(series_id,edition_id));
CREATE TABLE file_manifests(file_id TEXT PRIMARY KEY REFERENCES files(id),stamp TEXT NOT NULL,archive_sha TEXT NOT NULL,digest TEXT NOT NULL,page_count INTEGER NOT NULL,verified_at TEXT NOT NULL DEFAULT(strftime('%Y-%m-%dT%H:%M:%fZ','now')));
CREATE TABLE archive_pages(file_id TEXT NOT NULL REFERENCES file_manifests(file_id) ON DELETE CASCADE,ordinal INTEGER NOT NULL,name TEXT NOT NULL,sha256 TEXT NOT NULL,PRIMARY KEY(file_id,ordinal));
CREATE TABLE curation_relations(
 id TEXT PRIMARY KEY,left_edition TEXT NOT NULL REFERENCES editions(id),right_edition TEXT NOT NULL REFERENCES editions(id),
 suggested_kind TEXT NOT NULL,chosen_kind TEXT,state TEXT NOT NULL DEFAULT 'pending' CHECK(state IN ('pending','accepted','rejected')),
 confidence TEXT NOT NULL CHECK(confidence IN ('source','content','hint')),reason TEXT NOT NULL,
 fingerprint TEXT NOT NULL,version INTEGER NOT NULL DEFAULT 1,manual INTEGER NOT NULL DEFAULT 0,
 stale INTEGER NOT NULL DEFAULT 0,active INTEGER NOT NULL DEFAULT 1,comparison_json TEXT,proof_json TEXT,
 CHECK(left_edition<>right_edition)
);
CREATE INDEX relations_by_state ON curation_relations(state,active,stale,id);
CREATE TABLE relation_history(relation_id TEXT NOT NULL REFERENCES curation_relations(id),version INTEGER NOT NULL,decision_json TEXT NOT NULL,created_at TEXT NOT NULL DEFAULT(strftime('%Y-%m-%dT%H:%M:%fZ','now')),PRIMARY KEY(relation_id,version));
CREATE INDEX edition_source_lookup ON edition_sources(provider,native_id,edition_id);
CREATE TRIGGER curate_edition AFTER INSERT ON editions BEGIN INSERT INTO curation_dirty SELECT new.id WHERE NOT EXISTS(SELECT 1 FROM curation_dirty WHERE edition_id=new.id); END;
CREATE TRIGGER curate_work AFTER UPDATE OF display_title,manual_title ON works BEGIN INSERT INTO curation_dirty SELECT id FROM editions WHERE work_id=new.id AND id NOT IN (SELECT edition_id FROM curation_dirty); END;
CREATE TRIGGER curate_artist_insert AFTER INSERT ON edition_artists BEGIN INSERT INTO curation_dirty SELECT new.edition_id WHERE NOT EXISTS(SELECT 1 FROM curation_dirty WHERE edition_id=new.edition_id); END;
CREATE TRIGGER curate_artist_delete AFTER DELETE ON edition_artists BEGIN INSERT INTO curation_dirty SELECT old.edition_id WHERE NOT EXISTS(SELECT 1 FROM curation_dirty WHERE edition_id=old.edition_id); END;
CREATE TRIGGER curate_source_insert AFTER INSERT ON edition_sources BEGIN INSERT INTO curation_dirty SELECT new.edition_id WHERE NOT EXISTS(SELECT 1 FROM curation_dirty WHERE edition_id=new.edition_id); END;
CREATE TRIGGER curate_source_delete AFTER DELETE ON edition_sources BEGIN INSERT INTO curation_dirty SELECT old.edition_id WHERE NOT EXISTS(SELECT 1 FROM curation_dirty WHERE edition_id=old.edition_id); END;
CREATE TRIGGER curate_gallery AFTER UPDATE ON source_galleries BEGIN INSERT INTO curation_dirty SELECT edition_id FROM edition_sources WHERE provider=new.provider AND native_id=new.native_id AND edition_id NOT IN (SELECT edition_id FROM curation_dirty); END;
CREATE TRIGGER curate_file_insert AFTER INSERT ON files BEGIN INSERT INTO curation_dirty SELECT new.edition_id WHERE NOT EXISTS(SELECT 1 FROM curation_dirty WHERE edition_id=new.edition_id); END;
CREATE TRIGGER curate_file_update AFTER UPDATE ON files BEGIN INSERT INTO curation_dirty SELECT new.edition_id WHERE NOT EXISTS(SELECT 1 FROM curation_dirty WHERE edition_id=new.edition_id); END;
CREATE TRIGGER curate_manifest_insert AFTER INSERT ON file_manifests BEGIN INSERT INTO curation_dirty SELECT edition_id FROM files WHERE id=new.file_id AND edition_id NOT IN (SELECT edition_id FROM curation_dirty); END;
CREATE TRIGGER curate_manifest_update AFTER UPDATE ON file_manifests BEGIN INSERT INTO curation_dirty SELECT edition_id FROM files WHERE id=new.file_id AND edition_id NOT IN (SELECT edition_id FROM curation_dirty); END;

CREATE TRIGGER curate_edition_update AFTER UPDATE ON editions BEGIN INSERT INTO curation_dirty SELECT new.id WHERE NOT EXISTS(SELECT 1 FROM curation_dirty WHERE edition_id=new.id); END;
CREATE TRIGGER curate_artist_update AFTER UPDATE ON edition_artists BEGIN INSERT INTO curation_dirty SELECT old.edition_id WHERE NOT EXISTS(SELECT 1 FROM curation_dirty WHERE edition_id=old.edition_id); INSERT INTO curation_dirty SELECT new.edition_id WHERE NOT EXISTS(SELECT 1 FROM curation_dirty WHERE edition_id=new.edition_id); END;
