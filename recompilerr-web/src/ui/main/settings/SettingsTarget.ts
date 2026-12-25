/** Part of Settings that waits for the server on its own, without blocking the others. */
export type SettingsTarget =
  | 'opencode-token'
  | 'opencode-model'
  | 'github-token'
  | 'cloud-zip-password'
  | 'cloud-folders'
  | 'cloud-oauth-start'
  | 'cloud-oauth-exchange'
  | 'cloud-disconnect'
  | 'api-auth-policy';
