ALTER TABLE catalog_meta ADD COLUMN revision INTEGER NOT NULL DEFAULT 0;
ALTER TABLE works ADD COLUMN sort_title TEXT NOT NULL DEFAULT '';
UPDATE works SET sort_title=lower(display_title);
ALTER TABLE files ADD COLUMN root_path TEXT;
ALTER TABLE files ADD COLUMN file_size INTEGER;
ALTER TABLE files ADD COLUMN modified_ns TEXT;
ALTER TABLE files ADD COLUMN collection TEXT NOT NULL DEFAULT 'store';
ALTER TABLE files ADD COLUMN retained INTEGER NOT NULL DEFAULT 0;
ALTER TABLE files ADD COLUMN file_state TEXT NOT NULL DEFAULT 'unverified';
CREATE TABLE edition_artists (
 edition_id TEXT NOT NULL REFERENCES editions(id), name TEXT NOT NULL,
 PRIMARY KEY(edition_id,name)
);
CREATE TABLE edition_tags (
 edition_id TEXT NOT NULL REFERENCES editions(id), namespace TEXT NOT NULL, value TEXT NOT NULL,
 PRIMARY KEY(edition_id,namespace,value)
);
CREATE TABLE collections (id TEXT PRIMARY KEY, name TEXT NOT NULL, origin TEXT NOT NULL);
CREATE TABLE collection_files (
 collection_id TEXT NOT NULL REFERENCES collections(id), file_id TEXT NOT NULL REFERENCES files(id),
 PRIMARY KEY(collection_id,file_id)
);
CREATE TABLE search_documents (id INTEGER PRIMARY KEY, file_id TEXT NOT NULL UNIQUE REFERENCES files(id), text TEXT NOT NULL);
CREATE VIRTUAL TABLE search_fts USING fts5(text,content='search_documents',content_rowid='id',tokenize='trigram');
CREATE TRIGGER search_insert AFTER INSERT ON search_documents BEGIN
 INSERT INTO search_fts(rowid,text) VALUES(new.id,new.text);
END;
CREATE TRIGGER search_delete AFTER DELETE ON search_documents BEGIN
 INSERT INTO search_fts(search_fts,rowid,text) VALUES('delete',old.id,old.text);
END;
CREATE TRIGGER search_update AFTER UPDATE ON search_documents BEGIN
 INSERT INTO search_fts(search_fts,rowid,text) VALUES('delete',old.id,old.text);
 INSERT INTO search_fts(rowid,text) VALUES(new.id,new.text);
END;
INSERT INTO search_documents(file_id,text) SELECT f.id,lower(w.display_title) FROM files f JOIN editions e ON e.id=f.edition_id JOIN works w ON w.id=e.work_id;
CREATE INDEX files_by_collection ON files(collection,file_state);
CREATE INDEX works_by_title ON works(sort_title,id);
CREATE TABLE app_settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
