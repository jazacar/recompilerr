-- Whether the file of a ROM in the cloud has the ZIP password. Google Drive only stores such files, and
-- WebDAV had none before this version. For a ROM in the local disk it is always 0: look at the file.
ALTER TABLE games ADD COLUMN rom_encrypted INTEGER NOT NULL DEFAULT 0;
UPDATE games SET rom_encrypted = 1 WHERE rom_path LIKE 'cloud://%';
