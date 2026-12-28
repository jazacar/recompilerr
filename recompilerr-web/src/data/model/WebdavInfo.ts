/** The WebDAV storage of the settings and its state. Only administrators get it. */
export interface WebdavInfo {
  url: string;
  username: string;
  root_folder: string;
  storage_id: string;
  /** False after it is disconnected: connecting it again only needs the password. */
  connected: boolean;
  has_ca_certificate: boolean;
  /** The password and the files travel without encryption. */
  insecure_http: boolean;
  encrypt_files: boolean;
}
