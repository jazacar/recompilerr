/** The WebDAV storage of the settings. It stays after it is disconnected, without the password. */
export interface WebdavConfig {
  url: string;
  username: string;
  /** Path of the folder of Recompilerr in the account. */
  root_folder: string;
  storage_id: string;
  /** PEM text of the authority that signed the certificate of the server, if it is not a public one. */
  ca_certificate?: string | null;
  /** Whether new files get the ZIP password. */
  encrypt_files: boolean;
}
