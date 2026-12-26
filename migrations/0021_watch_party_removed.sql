-- The users the host removed from a Watch Party room. They stay out until the
-- host invites them again.
CREATE TABLE watch_party_removed (
	room_id TEXT NOT NULL REFERENCES watch_party_rooms (id) ON DELETE CASCADE,
	user_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
	PRIMARY KEY (room_id, user_id)
);
