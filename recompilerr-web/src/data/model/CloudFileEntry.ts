export interface CloudFileEntry {
  id: string;
  name: string;
  is_folder: boolean;
  size_bytes: number;
  mime_type: string;
  modified_at?: string | null;
}
