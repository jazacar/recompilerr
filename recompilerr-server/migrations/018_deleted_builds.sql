-- The builds of the newest version of the project that an administrator deleted, as JSON, so that the
-- automatic update does not build them again
ALTER TABLE games ADD COLUMN deleted_builds_json TEXT NOT NULL DEFAULT '[]';
