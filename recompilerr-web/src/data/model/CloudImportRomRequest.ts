export interface CloudImportRomRequest {
  file_id: string;
  file_name: string;
  console_id: string;
  game_name?: string;
  auto_recompile?: boolean;
  /** Answers at once with the import, if the storage can go on with it alone. */
  background?: boolean;
}
