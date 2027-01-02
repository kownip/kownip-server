-- Lists of titles sort by the bytes of sort_title, on Postgres with COLLATE "C".
-- The indexes had the collation of the database there, so Postgres could not use
-- them and sorted every title for each page. SQLite always compares bytes.
-- @postgres
DROP INDEX movies_title;
CREATE INDEX movies_title ON movies (sort_title COLLATE "C", id);
DROP INDEX movies_library_title;
CREATE INDEX movies_library_title ON movies (library_id, sort_title COLLATE "C", id);
DROP INDEX movies_year_title;
CREATE INDEX movies_year_title ON movies (year, sort_title COLLATE "C", id);
DROP INDEX series_title;
CREATE INDEX series_title ON series (sort_title COLLATE "C", id);
DROP INDEX series_library_title;
CREATE INDEX series_library_title ON series (library_id, sort_title COLLATE "C", id);
DROP INDEX series_year_title;
CREATE INDEX series_year_title ON series (year, sort_title COLLATE "C", id);
-- @end
