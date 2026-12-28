import type { WebdavMissingIdAction } from './WebdavMissingIdAction';

export interface WebdavConnectRequest {
  url: string;
  username: string;
  /** Without it, the server uses the saved one if the server and the user did not change. */
  password?: string;
  root_folder?: string;
  /** Empty to remove the saved one. */
  ca_certificate?: string;
  encrypt_files?: boolean;
  /** Answer to `cloud_root_folder_missing`. */
  create_root_folder?: boolean;
  /** Answer to `cloud_storage_id_missing`. `restore` only if the error has `storage_id`. */
  missing_id_action?: WebdavMissingIdAction;
}
