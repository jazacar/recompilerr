-- Start and last output of the running build (JSON), so that clients can show that it is alive
ALTER TABLE games ADD COLUMN build_activity_json TEXT;
