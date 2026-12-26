-- Ranked project candidates discovered for a game, with build feasibility and fallback state.
ALTER TABLE games ADD COLUMN candidates_json TEXT NOT NULL DEFAULT '[]';
