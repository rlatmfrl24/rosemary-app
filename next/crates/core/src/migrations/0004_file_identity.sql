ALTER TABLE files ADD COLUMN native_stamp TEXT;
ALTER TABLE file_path_history ADD COLUMN source_stamp TEXT;
ALTER TABLE file_path_history ADD COLUMN target_stamp TEXT;
ALTER TABLE file_path_history ADD COLUMN sha256 TEXT;
CREATE INDEX path_history_by_file ON file_path_history(file_id);
UPDATE files SET file_state='unverified' WHERE file_state='available';
UPDATE files SET file_state='conflict' WHERE id IN (SELECT file_id FROM file_path_history);
