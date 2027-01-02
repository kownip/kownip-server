-- A download that is over for kownip but that its client did not delete yet:
-- the call failed. The download refresh asks the client again until it did.
ALTER TABLE grabs ADD COLUMN removal_owed BOOLEAN NOT NULL DEFAULT FALSE;
