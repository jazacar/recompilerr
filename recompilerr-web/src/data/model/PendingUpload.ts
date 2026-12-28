/** A finished build whose package is on the disk of the server until it is in the cloud. */
export interface PendingUpload {
  id: string;
  target_os: string;
  version: string;
  commit_hash: string;
  file_name: string;
  size_bytes: number;
  /** Failed ones. The first upload can be running while it is 0. */
  attempts: number;
  /** In the past while it is uploaded, or if its storage is not connected. */
  next_attempt_at?: string | null;
  /** Only administrators get it. */
  last_error?: string | null;
}
