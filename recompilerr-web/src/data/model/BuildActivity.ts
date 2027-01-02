import type { GpuVendor } from './GpuVendor';
import type { TargetOsId } from './TargetOsId';

export interface BuildActivity {
  started_at: string;
  last_activity_at: string;
  /** The current step does not say how far it is */
  indeterminate: boolean;
  /** Target platform currently being compiled */
  target_os?: TargetOsId | null;
  /** Target GPU vendor for the platform currently being compiled */
  gpu_vendor?: GpuVendor | null;
  /** 1-based position of the current platform in a multi-platform job */
  target_index?: number | null;
  /** Total number of platforms requested in the current job */
  target_total?: number | null;
}
