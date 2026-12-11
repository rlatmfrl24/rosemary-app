ALTER TABLE review_screening ADD COLUMN anchor_file_id TEXT;
ALTER TABLE review_screening ADD COLUMN anchor_focused INTEGER NOT NULL DEFAULT 0 CHECK(anchor_focused IN (0,1));
ALTER TABLE review_screening ADD COLUMN sort_order TEXT NOT NULL DEFAULT 'personalized' CHECK(sort_order IN ('personalized','registered','title'));
