-- A watched title that is played again keeps its watched mark. `replay` says
-- that its position is a place in that second playback, so it can resume.
ALTER TABLE watch_progress ADD COLUMN replay BOOLEAN NOT NULL DEFAULT FALSE;
