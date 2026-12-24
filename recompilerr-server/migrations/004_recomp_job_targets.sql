-- JSON list of the platforms that a job builds. NULL means every enabled one.
ALTER TABLE recomp_jobs ADD COLUMN targets TEXT;
