ALTER TABLE retention_batches ADD COLUMN hidden_file_ids TEXT
 CHECK(hidden_file_ids IS NULL OR json_type(hidden_file_ids)='array');
