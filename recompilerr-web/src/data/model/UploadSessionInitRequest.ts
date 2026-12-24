export interface UploadSessionInitRequest {
  file_name: string;
  total_bytes: number;
  console_id: string;
  game_name?: string;
  auto_recompile: boolean;
}
