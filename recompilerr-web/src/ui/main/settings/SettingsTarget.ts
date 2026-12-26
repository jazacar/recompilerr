/** Part of Settings that waits for the server on its own, without blocking the others. */
export type SettingsTarget =
  | 'ai-config-mode'
  | 'ai-provider'
  | 'ai-transport'
  | 'opencode-token'
  | 'opencode-model'
  | 'user-ai-provider'
  | 'user-ai-transport'
  | 'user-ai-token'
  | 'user-ai-model'
  | 'user-ai-clear'
  | 'github-token'
  | 'cloud-zip-password'
  | 'cloud-folders'
  | 'cloud-oauth-start'
  | 'cloud-oauth-exchange'
  | 'cloud-disconnect'
  | 'api-auth-policy';
