export interface BuildActivity {
  started_at: string;
  last_activity_at: string;
  /** The current step does not say how far it is */
  indeterminate: boolean;
}
