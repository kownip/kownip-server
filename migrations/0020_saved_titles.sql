-- The titles that a user keeps on a device to watch without a connection: one
-- row for each copy. The links of a copy carry the row's id and work as long
-- as the row does. session_id is the sign-in that uses the copy; the row
-- outlives it, so the same person can go on after a new sign-in.
CREATE TABLE saves (
	id           TEXT PRIMARY KEY,
	user_id      TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
	session_id   TEXT NOT NULL,
	device_id    TEXT NOT NULL,
	item_id      TEXT NOT NULL,
	-- No foreign keys: the check says what became of a file that is gone, and
	-- library_id says whether the user may still know of it.
	file_id      TEXT NOT NULL,
	library_id   TEXT NOT NULL,
	file_version TEXT NOT NULL,
	kind         TEXT NOT NULL CHECK (kind IN ('file', 'hls')),
	quality      TEXT NOT NULL CHECK (quality IN ('original', 'smaller')),
	-- The stream's path after the token of the link, which names its tracks;
	-- empty for the file as it is.
	location     TEXT NOT NULL,
	created_at   BIGINT NOT NULL,
	UNIQUE (user_id, device_id, file_id, file_version, kind, quality, location)
);
CREATE INDEX saves_session ON saves (session_id);
