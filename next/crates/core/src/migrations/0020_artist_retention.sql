ALTER TABLE retention_batches ADD COLUMN artist_retention INTEGER NOT NULL DEFAULT 0
 CHECK(artist_retention IN (0,1) AND (artist_retention=0 OR (from_reading_queue=1 AND quick_curation=0)));
