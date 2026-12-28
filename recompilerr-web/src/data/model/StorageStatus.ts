export interface StorageStatus {
  total_bytes: number;
  roms_bytes: number;
  builds_bytes: number;
  cache_bytes: number;
  other_bytes?: number;
  free_bytes: number;
  roms_same_disk?: boolean;
  builds_same_disk?: boolean;
  work_same_disk?: boolean;
  worker_bytes?: number | null;
  worker_total_bytes?: number | null;
  worker_free_bytes?: number | null;
  worker_other_bytes?: number | null;
  worker_same_disk?: boolean | null;
  worker_min_free_bytes?: number | null;
  /** Build caches of all games. Missing until they are measured, and always for regular users. */
  build_cache_bytes?: number | null;
  data_dir: string;
  roms_dir: string;
  builds_dir: string;
  work_dir: string;
  worker_dir?: string | null;
}
