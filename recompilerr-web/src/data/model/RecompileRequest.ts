import type { TargetOsId } from './TargetOsId';

export interface RecompileRequest {
  /** Build during quiet hours too. */
  force?: boolean;
  /** Build only these platforms. By default, every enabled one. */
  targets?: TargetOsId[];
  /** Without `targets`: build only the enabled platforms that the game does not have yet. */
  only_missing?: boolean;
}
