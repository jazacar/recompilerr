export interface CloudPickerSession {
  access_token: string;
  expires_in_secs: number;
  client_id?: string | null;
  app_id?: string | null;
  api_key: string;
}
