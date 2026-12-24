export interface CloudImportRomRequest {
  file_id: string;
  file_name: string;
  console_id: string;
  game_name?: string;
  auto_recompile?: boolean;
}
