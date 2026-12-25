-- The titles a user took off Continue watching. The watch progress stays; the
-- row goes when the user plays something of the title again.
CREATE TABLE continue_removals (
	user_id    TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
	movie_id   TEXT REFERENCES movies (id) ON DELETE CASCADE,
	series_id  TEXT REFERENCES series (id) ON DELETE CASCADE,
	removed_at BIGINT NOT NULL,
	CHECK ((movie_id IS NULL) <> (series_id IS NULL)),
	UNIQUE (user_id, movie_id),
	UNIQUE (user_id, series_id)
);
CREATE INDEX continue_removals_movie ON continue_removals (movie_id);
CREATE INDEX continue_removals_series ON continue_removals (series_id);
