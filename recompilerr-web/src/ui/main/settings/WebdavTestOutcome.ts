/** How the last connection test of WebDAV ended, when connecting or with the saved connection. */
export interface WebdavTestOutcome {
  ok: boolean;
  /** Already translated. */
  message: string;
  code?: string;
  /** The step that failed. An error before the test has none. */
  step?: string;
  /** The folder that does not exist, with `cloud_root_folder_missing`. */
  folder?: string;
  /** Whether the server knows which storage lost its ID, with `cloud_storage_id_missing`. */
  canRestore?: boolean;
  usedBytes?: number | null;
  limitBytes?: number | null;
}
