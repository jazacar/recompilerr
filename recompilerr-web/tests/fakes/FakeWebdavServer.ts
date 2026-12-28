import { ApiError } from '../../src/data/remote/ApiError';
import type { WebdavConnectRequest } from '../../src/data/model/WebdavConnectRequest';

/** A WebDAV server in memory, with one account. */
export class FakeWebdavServer {
  url = 'https://nas.example.com/dav/';
  username = 'sample-user';
  password = 'Sample-pass-1';
  /** Folders of the account and the ID of the storage in each one, or null without it. */
  folders = new Map<string, string | null>();
  /** Makes the connection test fail. */
  failure: ApiError | null = null;
  usedBytes: number | null = 3 * 1024 ** 3;
  limitBytes: number | null = null;
  private nextId = 1;

  /** Gives the ID of the storage, or fails as the server does. */
  connect(req: WebdavConnectRequest, password: string, knownId: string | null): string {
    if (this.failure) throw this.failure;
    if (req.url !== this.url) {
      throw new ApiError(400, 'raw', 'cloud_url_not_webdav', undefined, { step: 'address' });
    }
    if (req.username !== this.username || password !== this.password) {
      throw new ApiError(400, 'raw', 'cloud_credentials_rejected', undefined, { step: 'address' });
    }
    const folder = `/${(req.root_folder ?? 'Recompilerr').replace(/^\/+/, '')}`;
    if (!this.folders.has(folder)) {
      if (!req.create_root_folder) {
        throw new ApiError(409, 'raw', 'cloud_root_folder_missing', undefined, {
          step: 'root_folder',
          folder,
        });
      }
      this.folders.set(folder, this.newId());
    }
    const id = this.folders.get(folder);
    if (id) return id;
    if (!req.missing_id_action) {
      throw new ApiError(409, 'raw', 'cloud_storage_id_missing', undefined, {
        step: 'storage_id',
        ...(knownId ? { storage_id: knownId } : {}),
      });
    }
    const chosen = req.missing_id_action === 'restore' && knownId ? knownId : this.newId();
    this.folders.set(folder, chosen);
    return chosen;
  }

  private newId(): string {
    return `storage-${this.nextId++}`;
  }
}
