import type { CloudImportStatus } from './CloudImportStatus';
import type { CloudImportStep } from './CloudImportStep';

/** An import of a file that is already in the WebDAV storage. The server goes on with it alone. */
export interface CloudImport {
  id: string;
  file_id: string;
  file_name: string;
  /** Unknown until the file is inspected. */
  size_bytes?: number | null;
  status: CloudImportStatus;
  step: CloudImportStep;
  game_id?: string | null;
  /** Why it failed, as the body of any other error. */
  error?: { error: string; code?: string; params?: Record<string, string | number> } | null;
  /** It left a file in the storage, which the server deletes later. */
  cleanup_pending: boolean;
  started_at: string;
  finished_at?: string | null;
}
