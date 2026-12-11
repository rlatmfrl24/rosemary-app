DROP INDEX one_staged_retention_per_file;
CREATE UNIQUE INDEX one_staged_retention_per_file ON retention_items(file_id) WHERE phase IN ('copied','published','removing');
CREATE TABLE retention_issues (
 batch_id TEXT NOT NULL REFERENCES retention_batches(id), file_id TEXT NOT NULL,
 title TEXT NOT NULL, path TEXT NOT NULL, message TEXT NOT NULL,
 PRIMARY KEY(batch_id,file_id)
);
UPDATE retention_batches SET state='completed'
 WHERE approved_at IS NOT NULL
 AND EXISTS(SELECT 1 FROM retention_items WHERE batch_id=retention_batches.id)
 AND NOT EXISTS(SELECT 1 FROM retention_items WHERE batch_id=retention_batches.id AND phase<>'done');
