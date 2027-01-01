-- The Discover page of each user as it was last made: the rows, and the titles
-- of each row by their titles_metadata id (JSON, see crates/search/src/discover).
CREATE TABLE discover_pages (
	user_id  TEXT PRIMARY KEY REFERENCES users (id) ON DELETE CASCADE,
	built_at BIGINT NOT NULL,
	page     TEXT NOT NULL
);

-- TMDB's lists the pages are made from, shared by every user. A list is asked
-- again when it is old, and deleted when nothing has asked for it for a month.
CREATE TABLE discover_lists (
	list_key   TEXT PRIMARY KEY,
	fetched_at BIGINT NOT NULL,
	items      TEXT NOT NULL
);
CREATE INDEX discover_lists_fetched ON discover_lists (fetched_at);

-- "Has this user played anything since their page was made?"
CREATE INDEX playback_history_user_seen ON playback_history (user_id, last_seen_at);
