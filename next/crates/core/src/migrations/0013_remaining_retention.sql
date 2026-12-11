ALTER TABLE retention_batches ADD COLUMN from_reading_queue INTEGER NOT NULL DEFAULT 0
 CHECK(from_reading_queue IN (0,1));
