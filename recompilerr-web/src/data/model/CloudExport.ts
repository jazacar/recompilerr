import type { CloudExportResult } from './CloudExportResult';
import type { CloudImportStatus } from './CloudImportStatus';
import type { CloudImportStep } from './CloudImportStep';

/** An export of a build to the WebDAV storage. The server goes on with it alone. */
export interface CloudExport {
  id: string;
  game_id: string;
  artifact_id: string;
  file_name: string;
  size_bytes?: number | null;
  /** The server never says `interrupted`: its list is lost when it restarts, and the web says it. */
  status: CloudImportStatus;
  step: CloudImportStep;
  /** Only if it is completed. */
  result?: CloudExportResult | null;
  /** Why it failed, as the body of any other error. */
  error?: { error: string; code?: string; params?: Record<string, string | number> } | null;
  started_at: string;
  finished_at?: string | null;
}
