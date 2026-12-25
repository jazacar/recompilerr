import type { BuildMetrics } from '../../../../data/model/BuildMetrics';
import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppIcon } from '../../../components/AppIcon';

/** Compact live CPU utilization indicator for a running build (admin-only). */
export function BuildCpuUsageLine({ metrics }: { metrics: BuildMetrics }) {
  const { t } = useI18n();
  const safePercent = Number.isFinite(metrics.cpu_percent) ? metrics.cpu_percent : 0;
  const percent = Math.round(Math.max(0, Math.min(100, safePercent)));
  const assigned = Math.max(
    1,
    Math.round(Number.isFinite(metrics.cpu_cores_assigned) ? metrics.cpu_cores_assigned : 1),
  );
  const safeUsed = Number.isFinite(metrics.cpu_cores_used) ? metrics.cpu_cores_used : 0;
  const clampedUsed = Math.max(0, Math.min(assigned, safeUsed));
  const used = (Math.round(clampedUsed * 10) / 10).toFixed(1);
  const loadState = percent < 10 ? 'idle' : percent >= 75 ? 'high' : 'active';
  const labelKey =
    assigned === 1 ? 'main_game_detail_build_cpu_single' : 'main_game_detail_build_cpu';

  return (
    <div
      className="build-cpu-pill"
      data-load={loadState}
      data-testid={RecompilerrTestTags.MAIN_GAME_DETAIL_BUILD_CPU}
    >
      <AppIcon name="cpu" size="14px" className="build-cpu-pill__icon" />
      <span className="t-mono build-cpu-pill__text">
        {t(labelKey, { percent, used, assigned })}
      </span>
      <span className="build-cpu-pill__meter" aria-hidden="true">
        <span className="build-cpu-pill__fill" style={{ width: `${percent}%` }} />
      </span>
    </div>
  );
}
