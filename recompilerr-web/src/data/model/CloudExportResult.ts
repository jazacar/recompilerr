import type { CloudProviderId } from './CloudProviderId';

export interface CloudExportResult {
  provider_id: CloudProviderId;
  file_id: string;
  file_name: string;
  web_view_link?: string | null;
  size_bytes: number;
  encrypted_aes256: boolean;
}
