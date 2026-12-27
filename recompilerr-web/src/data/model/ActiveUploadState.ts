export interface ActiveUploadState {
  id: string;
  file: File;
  file_name: string;
  game_name: string;
  console_id: string;
  total_bytes: number;
  uploaded_bytes: number;
  chunk_size: number;
  speed_bytes_per_sec: number;
  eta_seconds: number | null;
  paused: boolean;
  minimized: boolean;
  auto_recompile: boolean;
  completing: boolean;
  /** The server has not confirmed the cancellation yet. */
  canceling: boolean;
  error?: string | null;
}
