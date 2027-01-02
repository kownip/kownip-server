-- The TMDB id of what was played: the film, or the series of the episode. The
-- other ids of a row point at library rows, which go some time after the files
-- are deleted. Discover then still knows what a user has seen.
ALTER TABLE playback_history ADD COLUMN tmdb_id TEXT;
UPDATE playback_history SET tmdb_id = COALESCE(
	(SELECT x.external_id FROM external_ids x
		WHERE x.owner_kind = CASE WHEN playback_history.owner_kind = 'movie' THEN 'movie' ELSE 'series' END
		AND x.owner_id = COALESCE(playback_history.series_id, playback_history.owner_id)
		AND x.provider = 'tmdb'),
	(SELECT t.provider_id FROM movies o JOIN titles_metadata t ON t.id = o.metadata_id
		WHERE playback_history.owner_kind = 'movie' AND o.id = playback_history.owner_id
		AND t.provider = 'tmdb'),
	(SELECT t.provider_id FROM series o JOIN titles_metadata t ON t.id = o.metadata_id
		WHERE o.id = playback_history.series_id AND t.provider = 'tmdb'));
