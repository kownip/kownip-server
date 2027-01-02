-- What the import found about the title in the names of a download's files.
-- NULL: nothing against it. `other_title`: the files name another title, so
-- the download waits for an administrator. `trusted`: an administrator said
-- to import it anyway.
ALTER TABLE grabs ADD COLUMN title_check TEXT;
