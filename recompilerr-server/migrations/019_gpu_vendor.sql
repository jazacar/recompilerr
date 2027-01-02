-- Per-platform GPU vendor target for recompilation jobs and compiled build artifacts (Issue #244).
ALTER TABLE recomp_jobs ADD COLUMN gpu_vendor TEXT;
ALTER TABLE build_artifacts ADD COLUMN gpu_vendor TEXT;
