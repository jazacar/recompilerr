import type { AppSettings } from '../../../../data/model/AppSettings';
import type { StorageStatus } from '../../../../data/model/StorageStatus';
import { useI18n } from '../../../../i18n/useI18n';
import { FormatHelper } from '../../../../util/FormatHelper';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppIcon } from '../../../components/AppIcon';
import type { SettingsDraft } from '../SettingsDraft';
import type { StorageBarSegment } from './StorageBarSegment';
import { StorageDiskBar } from './StorageDiskBar';
import { StorageRetentionSetting } from './StorageRetentionSetting';

const GIB = 1024 ** 3;
const DEFAULT_DANGER_FREE_BYTES = 1 * GIB;
const DEFAULT_WARN_FREE_BYTES = 5 * GIB;
const LOW_RATIO_THRESHOLD = 0.1;
const LOW_RATIO_MAX_FREE_BYTES = 20 * GIB;

type SpaceTone = 'normal' | 'warning' | 'danger';

interface SpaceEvaluation {
  tone: SpaceTone;
  reason: 'none' | 'below_min' | 'near_min' | 'low';
}

function evaluateSpace(
  totalBytes: number,
  freeBytes: number,
  minFreeBytes?: number | null,
): SpaceEvaluation {
  if (totalBytes <= 0) {
    return { tone: 'normal', reason: 'none' };
  }
  const hasMin = minFreeBytes != null && minFreeBytes > 0;
  if (hasMin && freeBytes < minFreeBytes) {
    return { tone: 'danger', reason: 'below_min' };
  }
  if (!hasMin && freeBytes < DEFAULT_DANGER_FREE_BYTES) {
    return { tone: 'danger', reason: 'low' };
  }
  if (hasMin && freeBytes < minFreeBytes * 2) {
    return { tone: 'warning', reason: 'near_min' };
  }
  if (!hasMin && freeBytes < DEFAULT_WARN_FREE_BYTES) {
    return { tone: 'warning', reason: 'low' };
  }
  if (freeBytes / totalBytes < LOW_RATIO_THRESHOLD && freeBytes < LOW_RATIO_MAX_FREE_BYTES) {
    return { tone: 'warning', reason: hasMin ? 'near_min' : 'low' };
  }
  return { tone: 'normal', reason: 'none' };
}

export function LocalStoragePanel({
  settings,
  storage,
  onAdjust,
}: {
  settings: AppSettings;
  storage: StorageStatus | undefined;
  onAdjust: (draft: SettingsDraft, toastKey?: string) => void;
}) {
  const { t } = useI18n();
  const totalBytes = Math.max(1, storage?.total_bytes ?? 1);
  const romsBytes = storage?.roms_bytes ?? 0;
  const buildsBytes = storage?.builds_bytes ?? 0;
  const cacheBytes = storage?.cache_bytes ?? 0;
  const romsSameDisk = storage?.roms_same_disk ?? true;
  const buildsSameDisk = storage?.builds_same_disk ?? true;
  const workSameDisk = storage?.work_same_disk ?? true;

  const hasWorker = storage?.worker_bytes != null || Boolean(storage?.worker_dir);
  const workerBytes = storage?.worker_bytes ?? 0;
  const workerSameDisk = hasWorker ? (storage?.worker_same_disk ?? true) : false;
  const hasSeparateWorkerDisk =
    hasWorker &&
    !workerSameDisk &&
    storage?.worker_total_bytes != null &&
    storage?.worker_free_bytes != null;

  const recompilerrOnDataDisk =
    (romsSameDisk ? romsBytes : 0) +
    (buildsSameDisk ? buildsBytes : 0) +
    (workSameDisk ? cacheBytes : 0) +
    (workerSameDisk ? workerBytes : 0);

  const freeBytes = Math.min(
    totalBytes,
    Math.max(0, storage?.free_bytes ?? Math.max(0, totalBytes - recompilerrOnDataDisk)),
  );
  const diskUsedBytes = Math.max(0, totalBytes - freeBytes);
  const otherBytes =
    storage?.other_bytes ?? Math.max(0, diskUsedBytes - recompilerrOnDataDisk);

  const separateDiskLabel = t('main_settings_storage_disk_separate');

  const mainSegments: StorageBarSegment[] = [
    {
      id: 'roms',
      label: t('main_settings_storage_disk_roms'),
      bytes: romsBytes,
      color: 'var(--brand-primary)',
      onDisk: romsSameDisk,
      separateDiskLabel,
    },
    {
      id: 'builds',
      label: t('main_settings_storage_disk_builds'),
      bytes: buildsBytes,
      color: 'var(--status-ready)',
      onDisk: buildsSameDisk,
      separateDiskLabel,
    },
    {
      id: 'cache',
      label: t('main_settings_storage_disk_cache'),
      bytes: cacheBytes,
      color: 'var(--status-update)',
      onDisk: workSameDisk,
      separateDiskLabel,
    },
  ];

  if (hasWorker && !hasSeparateWorkerDisk) {
    mainSegments.push({
      id: 'worker',
      label: t('main_settings_storage_disk_worker'),
      bytes: workerBytes,
      color: 'var(--status-working)',
      onDisk: workerSameDisk,
      separateDiskLabel,
    });
  }

  mainSegments.push({
    id: 'other',
    label: t('main_settings_storage_disk_other'),
    bytes: otherBytes,
    color: 'var(--storage-other)',
    onDisk: true,
  });

  const workerMinFree = storage?.worker_min_free_bytes ?? null;
  const mainEval = storage
    ? evaluateSpace(
        storage.total_bytes,
        freeBytes,
        workerSameDisk ? workerMinFree : null,
      )
    : { tone: 'normal' as const, reason: 'none' as const };

  const workerTotalBytes = storage?.worker_total_bytes ?? 0;
  const workerFreeBytes = Math.min(
    workerTotalBytes,
    Math.max(0, storage?.worker_free_bytes ?? 0),
  );
  const workerUsedBytes = Math.max(0, workerTotalBytes - workerFreeBytes);
  const workerOtherBytes =
    storage?.worker_other_bytes ?? Math.max(0, workerUsedBytes - workerBytes);

  const workerEval = hasSeparateWorkerDisk
    ? evaluateSpace(workerTotalBytes, workerFreeBytes, workerMinFree)
    : { tone: 'normal' as const, reason: 'none' as const };

  const workerSegments: StorageBarSegment[] = hasSeparateWorkerDisk
    ? [
        {
          id: 'worker',
          label: t('main_settings_storage_disk_worker'),
          bytes: workerBytes,
          color: 'var(--status-working)',
          onDisk: true,
        },
        {
          id: 'other',
          label: t('main_settings_storage_disk_other'),
          bytes: workerOtherBytes,
          color: 'var(--storage-other)',
          onDisk: true,
        },
      ]
    : [];

  const mainUsedPercent = Math.round((diskUsedBytes / totalBytes) * 100);
  const workerUsedPercent =
    workerTotalBytes > 0 ? Math.round((workerUsedBytes / workerTotalBytes) * 100) : 0;

  const warnings: { key: string; tone: 'warning' | 'danger'; message: string }[] = [];
  if (mainEval.tone !== 'normal') {
    const message =
      mainEval.reason === 'below_min' && workerMinFree
        ? t('main_settings_storage_low_space_worker_min', {
            free: FormatHelper.formatGb(freeBytes),
            min: FormatHelper.formatGb(workerMinFree),
          })
        : mainEval.reason === 'near_min' && workerMinFree
          ? t('main_settings_storage_low_space_worker_near_min', {
              free: FormatHelper.formatGb(freeBytes),
              percent: mainUsedPercent,
              min: FormatHelper.formatGb(workerMinFree),
            })
          : t('main_settings_storage_low_space_warning', {
              free: FormatHelper.formatGb(freeBytes),
              percent: mainUsedPercent,
            });
    warnings.push({ key: 'main', tone: mainEval.tone, message });
  }

  if (hasSeparateWorkerDisk && workerEval.tone !== 'normal') {
    const message =
      workerEval.reason === 'below_min' && workerMinFree
        ? t('main_settings_storage_worker_low_space_min', {
            free: FormatHelper.formatGb(workerFreeBytes),
            min: FormatHelper.formatGb(workerMinFree),
          })
        : workerEval.reason === 'near_min' && workerMinFree
          ? t('main_settings_storage_worker_low_space_near_min', {
              free: FormatHelper.formatGb(workerFreeBytes),
              percent: workerUsedPercent,
              min: FormatHelper.formatGb(workerMinFree),
            })
          : t('main_settings_storage_worker_low_space_warning', {
              free: FormatHelper.formatGb(workerFreeBytes),
              percent: workerUsedPercent,
            });
    warnings.push({ key: 'worker', tone: workerEval.tone, message });
  }

  return (
    <section
      className="panel-card od-stack"
      style={{ '--od-gap': '16px' } as React.CSSProperties}
      data-testid={RecompilerrTestTags.MAIN_SETTINGS_STORAGE_LOCAL_PANEL}
    >
      <StorageDiskBar
        title={t('main_settings_storage_disk_title')}
        totalBytes={totalBytes}
        freeBytes={freeBytes}
        segments={mainSegments}
        freeTone={mainEval.tone}
        barTestId={RecompilerrTestTags.MAIN_SETTINGS_STORAGE_DISK_BAR}
        summaryTestId={RecompilerrTestTags.MAIN_SETTINGS_STORAGE_DISK_SUMMARY}
        legendTestId={RecompilerrTestTags.MAIN_SETTINGS_STORAGE_DISK_LEGEND}
      />

      {hasSeparateWorkerDisk ? (
        <div
          className="storage-worker-disk"
          data-testid={RecompilerrTestTags.MAIN_SETTINGS_STORAGE_WORKER_DISK}
        >
          <StorageDiskBar
            title={t('main_settings_storage_worker_disk_title')}
            titleAs="h3"
            totalBytes={workerTotalBytes}
            freeBytes={workerFreeBytes}
            segments={workerSegments}
            freeTone={workerEval.tone}
            barTestId={RecompilerrTestTags.MAIN_SETTINGS_STORAGE_WORKER_BAR}
          />
        </div>
      ) : null}

      {warnings.map((warning) => (
        <div
          key={warning.key}
          className={`info-banner storage-warning-banner ${
            warning.tone === 'danger' ? 'info-banner--error' : ''
          }`.trim()}
          role={warning.tone === 'danger' ? 'alert' : 'status'}
          data-testid={RecompilerrTestTags.MAIN_SETTINGS_STORAGE_LOW_SPACE_BANNER}
          data-tone={warning.tone}
        >
          <AppIcon
            name="alertTriangle"
            size="18px"
            className={
              warning.tone === 'danger' ? 'storage-tone--danger' : 'storage-tone--warning'
            }
          />
          <span className="t-caption od-fill">{warning.message}</span>
        </div>
      ))}

      {storage ? (
        <div
          className="storage-paths"
          data-testid={RecompilerrTestTags.MAIN_SETTINGS_STORAGE_PATHS}
        >
          <div className="storage-path-row">
            <span className="storage-path-row__label">{t('main_settings_storage_paths_data')}</span>
            <span className="storage-path-row__val" title={storage.data_dir}>
              {storage.data_dir}
            </span>
          </div>
          <div className="storage-path-row">
            <span className="storage-path-row__label">{t('main_settings_storage_paths_roms')}</span>
            <span className="storage-path-row__val" title={storage.roms_dir}>
              {storage.roms_dir}
            </span>
          </div>
          <div className="storage-path-row">
            <span className="storage-path-row__label">
              {t('main_settings_storage_paths_builds')}
            </span>
            <span className="storage-path-row__val" title={storage.builds_dir}>
              {storage.builds_dir}
            </span>
          </div>
          <div className="storage-path-row">
            <span className="storage-path-row__label">{t('main_settings_storage_paths_work')}</span>
            <span className="storage-path-row__val" title={storage.work_dir}>
              {storage.work_dir}
            </span>
          </div>
          {storage.worker_dir ? (
            <div className="storage-path-row">
              <span className="storage-path-row__label">
                {t('main_settings_storage_paths_worker')}
              </span>
              <span className="storage-path-row__val" title={storage.worker_dir}>
                {storage.worker_dir}
              </span>
            </div>
          ) : null}
        </div>
      ) : null}

      <StorageRetentionSetting retention={settings.retention} onAdjust={onAdjust} />
    </section>
  );
}
