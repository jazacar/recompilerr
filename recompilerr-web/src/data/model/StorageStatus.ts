export interface StorageStatus {
  total_bytes: number;
  roms_bytes: number;
  builds_bytes: number;
  cache_bytes: number;
  free_bytes: number;
  data_dir: string;
  roms_dir: string;
  builds_dir: string;
  work_dir: string;
}
