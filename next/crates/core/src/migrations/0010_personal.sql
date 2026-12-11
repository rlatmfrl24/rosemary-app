CREATE TABLE work_favorites(work_id TEXT PRIMARY KEY REFERENCES works(id));
CREATE TABLE followed_artists(artist_key TEXT PRIMARY KEY, name TEXT NOT NULL);
