export interface UploadSession {
  id: string;
  file_name: string;
  total_bytes: number;
  uploaded_bytes: number;
  chunk_size: number;
  console_id: string;
  game_name?: string;
  auto_recompile: boolean;
  status: string;
}
