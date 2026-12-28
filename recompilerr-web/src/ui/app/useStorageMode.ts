import type { StorageBackendMode } from '../../data/model/StorageBackendMode';
import { useSession } from './useSession';

export interface StorageModeInfo {
  mode: StorageBackendMode;
  isCloud: boolean;
  /** The games are in a WebDAV storage. */
  isWebdav: boolean;
  cloudConnected: boolean;
  /** Changes when the server shows the games of another storage. */
  scope: string;
  providerName: string;
  providerShortName: string;
  /** Whether new files get the ZIP password. Only WebDAV can store them without it. */
  encryptsFiles: boolean;
}

/** Active storage mode of the server. In local mode nothing of the cloud is offered. */
export function useStorageMode(): StorageModeInfo {
  const { serverStatus, cloudStatus } = useSession().state;
  const mode = serverStatus?.storage_backend ?? cloudStatus?.storage_backend ?? 'local';
  const isCloud = mode === 'cloud';
  const providerId = serverStatus?.active_cloud_provider ?? cloudStatus?.active_provider;
  const provider = cloudStatus?.providers.find((p) => p.id === providerId);
  return {
    mode,
    isCloud,
    isWebdav: isCloud && providerId === 'webdav',
    cloudConnected: serverStatus?.cloud_connected ?? cloudStatus?.connected ?? false,
    scope: isCloud ? `cloud:${providerId ?? ''}:${serverStatus?.storage_id ?? ''}` : 'local',
    providerName: provider?.name ?? 'Cloud',
    providerShortName: provider?.short_name ?? '',
    encryptsFiles: providerId !== 'webdav' || Boolean(cloudStatus?.webdav?.encrypt_files),
  };
}
