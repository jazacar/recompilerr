-- When the last search for a project ended, also if it found nothing. NULL for games searched
-- before this column existed.
ALTER TABLE games ADD COLUMN last_search_at TEXT;
