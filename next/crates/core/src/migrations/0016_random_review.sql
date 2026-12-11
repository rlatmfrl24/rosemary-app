CREATE TABLE random_review_progress (
 work_id TEXT PRIMARY KEY REFERENCES works(id),
 presentations INTEGER NOT NULL CHECK(presentations > 0),
 reviewed_at TEXT
);
