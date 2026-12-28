-- Whether the file of a build in the cloud has the ZIP password. Google Drive only stores such files, and
-- WebDAV had no builds before this version. The builds in the local disk never have it.
ALTER TABLE build_artifacts ADD COLUMN is_encrypted INTEGER NOT NULL DEFAULT 0;
UPDATE build_artifacts SET is_encrypted = 1 WHERE file_path LIKE 'cloud://%';
