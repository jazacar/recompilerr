-- Time of the last output of a running build that has printed nothing for a long time
ALTER TABLE games ADD COLUMN stalled_since TEXT;
