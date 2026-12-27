-- One file with two episodes (S01E01E02) counts for each of them.
-- video_files.owner_id stays the first episode; the others are here.
CREATE TABLE video_file_episodes (
	file_id    TEXT NOT NULL REFERENCES video_files (id) ON DELETE CASCADE,
	episode_id TEXT NOT NULL REFERENCES episodes (id) ON DELETE CASCADE,
	PRIMARY KEY (file_id, episode_id)
);
CREATE INDEX video_file_episodes_episode ON video_file_episodes (episode_id);

-- The files of each film and episode: a file with two episodes is two rows.
-- For a query that names its owners. A correlated subquery reads every file
-- through it on SQLite (see episode_files_sql in crates/catalog/src/episodes_of.rs).
CREATE VIEW owned_files AS
SELECT id, owner_kind, owner_id, library_id, rel_path, size, mtime_ms, version, edition, container,
	duration_ms, probed_at, added_at, removed_at, quality, languages, release_group, quality_source,
	release_title
FROM video_files
UNION ALL
SELECT f.id, f.owner_kind, x.episode_id, f.library_id, f.rel_path, f.size, f.mtime_ms, f.version, f.edition,
	f.container, f.duration_ms, f.probed_at, f.added_at, f.removed_at, f.quality, f.languages,
	f.release_group, f.quality_source, f.release_title
FROM video_file_episodes x JOIN video_files f ON f.id = x.file_id;

-- The files that were scanned before. The server reads their names once at its
-- next start and takes each one off the list.
CREATE TABLE video_file_episodes_unread (
	file_id TEXT PRIMARY KEY REFERENCES video_files (id) ON DELETE CASCADE
);
INSERT INTO video_file_episodes_unread (file_id)
SELECT id FROM video_files WHERE owner_kind = 'episode';
