-- What kind of failure `last_error` is (`connect`, `auth`, `http`, ...), so an
-- app can say it in its own words. NULL: no failure, or one from before this
-- column.
ALTER TABLE indexer_status ADD COLUMN last_error_code TEXT;
