import type { AppSettings } from '../../../data/model/AppSettings';

/** Values chosen with a switch, a list or a slider, shown while the server saves them. */
export type SettingsDraft = Partial<
  Pick<
    AppSettings,
    | 'opencode_model'
    | 'opencode_fallback_model'
    | 'cpu_assigned'
    | 'check_frequency'
    | 'auto_recompile'
    | 'retention'
    | 'quiet_enabled'
    | 'quiet_rules'
    | 'target_os'
  >
>;
