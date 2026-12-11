ALTER TABLE edition_artists ADD COLUMN inferred_from TEXT
    CHECK (inferred_from IN ('filename', 'source_title'));
