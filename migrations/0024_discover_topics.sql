-- A user has more than one Discover page: the one of everything ('' as the
-- topic), and one for each topic they look at, such as `anime` or `series/fr`.
CREATE TABLE discover_pages_by_topic (
	user_id  TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
	topic    TEXT NOT NULL,
	built_at BIGINT NOT NULL,
	page     TEXT NOT NULL,
	PRIMARY KEY (user_id, topic)
);
INSERT INTO discover_pages_by_topic (user_id, topic, built_at, page)
SELECT user_id, '', built_at, page FROM discover_pages;
DROP TABLE discover_pages;
ALTER TABLE discover_pages_by_topic RENAME TO discover_pages;
