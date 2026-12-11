CREATE TABLE review_sessions (
    id TEXT PRIMARY KEY,
    version INTEGER NOT NULL CHECK(version > 0),
    status TEXT NOT NULL CHECK(status IN ('draft','approved','complete','cancelled')),
    dismissed INTEGER NOT NULL DEFAULT 0 CHECK(dismissed IN (0,1)),
    draft_json TEXT NOT NULL CHECK(json_valid(draft_json))
);
CREATE UNIQUE INDEX review_one_active ON review_sessions((1)) WHERE status IN ('draft','approved');
CREATE TABLE review_screening (id INTEGER PRIMARY KEY CHECK(id=1), excluded_json TEXT NOT NULL, page INTEGER NOT NULL);
