/** Whether the saved keys of a console open its saved firmware. */
export interface FirmwareKeysCheck {
  /** `match`, `mismatch` or `unknown`, which is not an error */
  status: string;
  /** Names of keys, such as `master_key_0a`. Only with `mismatch`. */
  needed_key: string | null;
  newest_key: string | null;
}
