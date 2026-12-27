-- Merges library titles into the row each one is kept as (CT1). The caller
-- fills the temporary table title_merge (kind, drop_id, keep_id) with the
-- movie or series pairs and runs this in its transaction; this adds the
-- season and episode pairs, moves or merges everything that points at a
-- dropped row onto its kept row, and deletes the dropped rows. Kinds are the
-- owner kinds: 'movie', 'series', 'season', 'episode'. No kept row is also
-- dropped, so no mapping chains.
--
-- Rules: the kept row keeps its own values; where both sides hold a row with
-- the same key (an external id, a tag, provider data, credits of a provider)
-- the kept row's wins, and among dropped rows the one with the smallest id.
-- Watch progress keeps the newest save per user. A title or episode is
-- monitored when either side was; a missing quality profile comes from the
-- newest dropped row that has one. Images, files and history all move.

-- Seasons: a dropped season goes into the kept series' season of the same
-- number; when the kept series has none, the dropped season with the
-- smallest id of that number becomes it and the others go into it.
INSERT INTO title_merge (kind, drop_id, keep_id)
SELECT 'season', x.drop_id, x.keep_id FROM (
    SELECT d.id AS drop_id, COALESCE(
        (SELECT k.id FROM seasons k WHERE k.series_id = m.keep_id AND k.number = d.number),
        (SELECT MIN(o.id) FROM seasons o
            JOIN title_merge m2 ON m2.kind = 'series' AND m2.drop_id = o.series_id
            WHERE m2.keep_id = m.keep_id AND o.number = d.number)) AS keep_id
    FROM title_merge m JOIN seasons d ON d.series_id = m.drop_id
    WHERE m.kind = 'series') x
WHERE x.keep_id <> x.drop_id;

-- Episodes of a merged season: the same rule inside the season they go to.
INSERT INTO title_merge (kind, drop_id, keep_id)
SELECT 'episode', x.drop_id, x.keep_id FROM (
    SELECT e.id AS drop_id, COALESCE(
        (SELECT o.id FROM episodes o WHERE o.season_id = t.keep_id AND o.number = e.number),
        (SELECT MIN(o.id) FROM episodes o
            JOIN title_merge t2 ON t2.kind = 'season' AND t2.drop_id = o.season_id
            WHERE t2.keep_id = t.keep_id AND o.number = e.number)) AS keep_id
    FROM title_merge t JOIN episodes e ON e.season_id = t.drop_id
    WHERE t.kind = 'season') x
WHERE x.keep_id <> x.drop_id;

-- The episodes and seasons that stay move under the kept rows.
UPDATE episodes SET season_id = (SELECT t.keep_id FROM title_merge t
        WHERE t.kind = 'season' AND t.drop_id = episodes.season_id)
    WHERE season_id IN (SELECT drop_id FROM title_merge WHERE kind = 'season')
    AND id NOT IN (SELECT drop_id FROM title_merge WHERE kind = 'episode');
UPDATE seasons SET series_id = (SELECT t.keep_id FROM title_merge t
        WHERE t.kind = 'series' AND t.drop_id = seasons.series_id)
    WHERE series_id IN (SELECT drop_id FROM title_merge WHERE kind = 'series')
    AND id NOT IN (SELECT drop_id FROM title_merge WHERE kind = 'season');
UPDATE episodes SET series_id = (SELECT t.keep_id FROM title_merge t
        WHERE t.kind = 'series' AND t.drop_id = episodes.series_id)
    WHERE series_id IN (SELECT drop_id FROM title_merge WHERE kind = 'series')
    AND id NOT IN (SELECT drop_id FROM title_merge WHERE kind = 'episode');

-- Monitoring and the quality profile.
UPDATE movies SET monitored = TRUE WHERE NOT monitored AND id IN (
    SELECT t.keep_id FROM title_merge t JOIN movies d ON d.id = t.drop_id
    WHERE t.kind = 'movie' AND d.monitored);
UPDATE series SET monitored = TRUE WHERE NOT monitored AND id IN (
    SELECT t.keep_id FROM title_merge t JOIN series d ON d.id = t.drop_id
    WHERE t.kind = 'series' AND d.monitored);
UPDATE seasons SET monitored = TRUE WHERE NOT monitored AND id IN (
    SELECT t.keep_id FROM title_merge t JOIN seasons d ON d.id = t.drop_id
    WHERE t.kind = 'season' AND d.monitored);
UPDATE episodes SET monitored = TRUE WHERE NOT monitored AND id IN (
    SELECT t.keep_id FROM title_merge t JOIN episodes d ON d.id = t.drop_id
    WHERE t.kind = 'episode' AND d.monitored);
UPDATE movies SET profile_id = (SELECT d.profile_id FROM title_merge t
        JOIN movies d ON d.id = t.drop_id
        WHERE t.kind = 'movie' AND t.keep_id = movies.id AND d.profile_id IS NOT NULL
        ORDER BY d.added_at DESC, d.id DESC LIMIT 1)
    WHERE profile_id IS NULL AND id IN (SELECT keep_id FROM title_merge WHERE kind = 'movie');
UPDATE series SET profile_id = (SELECT d.profile_id FROM title_merge t
        JOIN series d ON d.id = t.drop_id
        WHERE t.kind = 'series' AND t.keep_id = series.id AND d.profile_id IS NOT NULL
        ORDER BY d.added_at DESC, d.id DESC LIMIT 1)
    WHERE profile_id IS NULL AND id IN (SELECT keep_id FROM title_merge WHERE kind = 'series');

-- Files and images move.
UPDATE video_files SET owner_id = (SELECT t.keep_id FROM title_merge t
        WHERE t.kind = video_files.owner_kind AND t.drop_id = video_files.owner_id)
    WHERE EXISTS (SELECT 1 FROM title_merge t
        WHERE t.kind = video_files.owner_kind AND t.drop_id = video_files.owner_id);
INSERT INTO video_file_episodes (file_id, episode_id)
SELECT x.file_id, t.keep_id FROM video_file_episodes x
    JOIN title_merge t ON t.kind = 'episode' AND t.drop_id = x.episode_id
    WHERE TRUE
ON CONFLICT (file_id, episode_id) DO NOTHING;
DELETE FROM video_file_episodes WHERE episode_id IN (SELECT drop_id FROM title_merge WHERE kind = 'episode')
    OR episode_id = (SELECT f.owner_id FROM video_files f WHERE f.id = video_file_episodes.file_id);
UPDATE images SET owner_id = (SELECT t.keep_id FROM title_merge t
        WHERE t.kind = images.owner_kind AND t.drop_id = images.owner_id)
    WHERE EXISTS (SELECT 1 FROM title_merge t
        WHERE t.kind = images.owner_kind AND t.drop_id = images.owner_id);
UPDATE episodes SET has_file = (
        EXISTS (SELECT 1 FROM video_files f
            WHERE f.owner_kind = 'episode' AND f.owner_id = episodes.id AND f.removed_at IS NULL)
        OR EXISTS (SELECT 1 FROM video_file_episodes x JOIN video_files f ON f.id = x.file_id
            WHERE x.episode_id = episodes.id AND f.removed_at IS NULL))
    WHERE id IN (SELECT keep_id FROM title_merge WHERE kind = 'episode');

-- Watch progress: every user with a moved row sees a new revision; then
-- the newest save of each user wins (a tie keeps the kept row's).
UPDATE progress_revisions SET revision = revision + 1 WHERE user_id IN (
    SELECT w.user_id FROM watch_progress w
    JOIN title_merge t ON t.kind = w.owner_kind AND t.drop_id = w.owner_id);
DELETE FROM watch_progress WHERE EXISTS (
    SELECT 1 FROM title_merge t JOIN watch_progress o
        ON o.user_id = watch_progress.user_id AND o.owner_kind = t.kind
    WHERE t.kind = watch_progress.owner_kind AND t.drop_id = watch_progress.owner_id
    AND ((o.owner_id = t.keep_id AND o.updated_at >= watch_progress.updated_at)
        OR EXISTS (SELECT 1 FROM title_merge t2
            WHERE t2.kind = t.kind AND t2.keep_id = t.keep_id AND t2.drop_id = o.owner_id
            AND t2.drop_id <> t.drop_id
            AND (o.updated_at > watch_progress.updated_at
                OR (o.updated_at = watch_progress.updated_at AND t2.drop_id < t.drop_id)))));
DELETE FROM watch_progress WHERE EXISTS (
    SELECT 1 FROM title_merge t JOIN watch_progress o
        ON o.user_id = watch_progress.user_id AND o.owner_kind = t.kind AND o.owner_id = t.drop_id
    WHERE t.kind = watch_progress.owner_kind AND t.keep_id = watch_progress.owner_id
    AND o.updated_at > watch_progress.updated_at);
UPDATE watch_progress SET owner_id = (SELECT t.keep_id FROM title_merge t
        WHERE t.kind = watch_progress.owner_kind AND t.drop_id = watch_progress.owner_id)
    WHERE EXISTS (SELECT 1 FROM title_merge t
        WHERE t.kind = watch_progress.owner_kind AND t.drop_id = watch_progress.owner_id);

-- Calendars: a user who follows either series follows the kept one, since
-- the first time they added one. The dropped rows go with their series.
INSERT INTO calendar_series (user_id, series_id, added_at)
SELECT c.user_id, t.keep_id, MIN(c.added_at) FROM calendar_series c
    JOIN title_merge t ON t.kind = 'series' AND t.drop_id = c.series_id
    WHERE TRUE GROUP BY c.user_id, t.keep_id
ON CONFLICT (user_id, series_id) DO UPDATE SET added_at = excluded.added_at
    WHERE excluded.added_at < calendar_series.added_at;

-- Titles taken off Continue watching: the kept title is off it too, unless the
-- user watched something of it since. The dropped rows go with their titles.
INSERT INTO continue_removals (user_id, movie_id, removed_at)
SELECT c.user_id, t.keep_id, MAX(c.removed_at) FROM continue_removals c
    JOIN title_merge t ON t.kind = 'movie' AND t.drop_id = c.movie_id
    WHERE NOT EXISTS (SELECT 1 FROM watch_progress w
        WHERE w.user_id = c.user_id AND w.owner_kind = 'movie' AND w.owner_id = t.keep_id
        AND w.updated_at > c.removed_at)
    GROUP BY c.user_id, t.keep_id
ON CONFLICT (user_id, movie_id) DO NOTHING;
INSERT INTO continue_removals (user_id, series_id, removed_at)
SELECT c.user_id, t.keep_id, MAX(c.removed_at) FROM continue_removals c
    JOIN title_merge t ON t.kind = 'series' AND t.drop_id = c.series_id
    WHERE NOT EXISTS (SELECT 1 FROM watch_progress w
        JOIN episodes e ON e.id = w.owner_id AND e.series_id = t.keep_id
        WHERE w.user_id = c.user_id AND w.owner_kind = 'episode'
        AND w.updated_at > c.removed_at)
    GROUP BY c.user_id, t.keep_id
ON CONFLICT (user_id, series_id) DO NOTHING;

-- Keyed rows: the kept row's wins, then the smallest dropped id's.
DELETE FROM external_ids WHERE EXISTS (
    SELECT 1 FROM title_merge t JOIN external_ids o
        ON o.owner_kind = t.kind AND o.provider = external_ids.provider
    WHERE t.kind = external_ids.owner_kind AND t.drop_id = external_ids.owner_id
    AND (o.owner_id = t.keep_id OR EXISTS (SELECT 1 FROM title_merge t2
        WHERE t2.kind = t.kind AND t2.keep_id = t.keep_id AND t2.drop_id = o.owner_id
        AND t2.drop_id < t.drop_id)));
UPDATE external_ids SET owner_id = (SELECT t.keep_id FROM title_merge t
        WHERE t.kind = external_ids.owner_kind AND t.drop_id = external_ids.owner_id)
    WHERE EXISTS (SELECT 1 FROM title_merge t
        WHERE t.kind = external_ids.owner_kind AND t.drop_id = external_ids.owner_id);
DELETE FROM credits WHERE EXISTS (
    SELECT 1 FROM title_merge t JOIN credits o
        ON o.owner_kind = t.kind AND o.provider = credits.provider
    WHERE t.kind = credits.owner_kind AND t.drop_id = credits.owner_id
    AND (o.owner_id = t.keep_id OR EXISTS (SELECT 1 FROM title_merge t2
        WHERE t2.kind = t.kind AND t2.keep_id = t.keep_id AND t2.drop_id = o.owner_id
        AND t2.drop_id < t.drop_id)));
UPDATE credits SET owner_id = (SELECT t.keep_id FROM title_merge t
        WHERE t.kind = credits.owner_kind AND t.drop_id = credits.owner_id)
    WHERE EXISTS (SELECT 1 FROM title_merge t
        WHERE t.kind = credits.owner_kind AND t.drop_id = credits.owner_id);
DELETE FROM title_tags WHERE EXISTS (
    SELECT 1 FROM title_merge t JOIN title_tags o
        ON o.title_kind = t.kind AND o.tag = title_tags.tag
    WHERE t.kind = title_tags.title_kind AND t.drop_id = title_tags.title_id
    AND (o.title_id = t.keep_id OR EXISTS (SELECT 1 FROM title_merge t2
        WHERE t2.kind = t.kind AND t2.keep_id = t.keep_id AND t2.drop_id = o.title_id
        AND t2.drop_id < t.drop_id)));
UPDATE title_tags SET title_id = (SELECT t.keep_id FROM title_merge t
        WHERE t.kind = title_tags.title_kind AND t.drop_id = title_tags.title_id)
    WHERE EXISTS (SELECT 1 FROM title_merge t
        WHERE t.kind = title_tags.title_kind AND t.drop_id = title_tags.title_id);
DELETE FROM segment_scope WHERE EXISTS (
    SELECT 1 FROM title_merge t JOIN segment_scope o ON o.owner_kind = t.kind
    WHERE t.kind = segment_scope.owner_kind AND t.drop_id = segment_scope.owner_id
    AND (o.owner_id = t.keep_id OR EXISTS (SELECT 1 FROM title_merge t2
        WHERE t2.kind = t.kind AND t2.keep_id = t.keep_id AND t2.drop_id = o.owner_id
        AND t2.drop_id < t.drop_id)));
UPDATE segment_scope SET owner_id = (SELECT t.keep_id FROM title_merge t
        WHERE t.kind = segment_scope.owner_kind AND t.drop_id = segment_scope.owner_id)
    WHERE EXISTS (SELECT 1 FROM title_merge t
        WHERE t.kind = segment_scope.owner_kind AND t.drop_id = segment_scope.owner_id);

-- History, Watch Party rooms and segment runs.
UPDATE title_history SET title_id = (SELECT t.keep_id FROM title_merge t
        WHERE t.kind = title_history.title_kind AND t.drop_id = title_history.title_id)
    WHERE EXISTS (SELECT 1 FROM title_merge t
        WHERE t.kind = title_history.title_kind AND t.drop_id = title_history.title_id);
UPDATE title_history SET episode_id = (SELECT t.keep_id FROM title_merge t
        WHERE t.kind = 'episode' AND t.drop_id = title_history.episode_id)
    WHERE episode_id IN (SELECT drop_id FROM title_merge WHERE kind = 'episode');
UPDATE watch_party_rooms SET item_id = (SELECT t.keep_id FROM title_merge t
        WHERE t.kind IN ('movie', 'episode') AND t.drop_id = watch_party_rooms.item_id)
    WHERE item_id IN (SELECT drop_id FROM title_merge WHERE kind IN ('movie', 'episode'));
-- A merged season's episodes changed: its stored run no longer holds.
DELETE FROM segment_runs WHERE season_id IN (
    SELECT drop_id FROM title_merge WHERE kind = 'season'
    UNION SELECT keep_id FROM title_merge WHERE kind = 'season');

-- The dropped rows go.
DELETE FROM episodes WHERE id IN (SELECT drop_id FROM title_merge WHERE kind = 'episode');
DELETE FROM seasons WHERE id IN (SELECT drop_id FROM title_merge WHERE kind = 'season');
DELETE FROM series WHERE id IN (SELECT drop_id FROM title_merge WHERE kind = 'series');
DELETE FROM movies WHERE id IN (SELECT drop_id FROM title_merge WHERE kind = 'movie');
