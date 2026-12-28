/** What the connection test of WebDAV does, in this order. */
export const WEBDAV_TEST_STEPS = [
  'address',
  'root_folder',
  'create_folder',
  'upload',
  'stat',
  'rename',
  'list',
  'read',
  'delete',
  'storage_id',
] as const;

export type WebdavTestStep = (typeof WEBDAV_TEST_STEPS)[number];
