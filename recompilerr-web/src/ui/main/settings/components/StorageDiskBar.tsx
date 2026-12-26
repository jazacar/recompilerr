import { useI18n } from '../../../../i18n/useI18n';
import { FormatHelper } from '../../../../util/FormatHelper';
import type { StorageBarSegment } from './StorageBarSegment';

export function StorageDiskBar({
  title,
  titleAs = 'h2',
  totalBytes,
  freeBytes,
  segments,
  freeTone = 'normal',
  barTestId,
  summaryTestId,
  legendTestId,
}: {
  title: string;
  titleAs?: 'h2' | 'h3';
  totalBytes: number;
  freeBytes: number;
  segments: StorageBarSegment[];
  freeTone?: 'normal' | 'warning' | 'danger';
  barTestId?: string;
  summaryTestId?: string;
  legendTestId?: string;
}) {
  const { t } = useI18n();
  const safeTotal = Math.max(1, totalBytes);
  const safeFree = Math.min(safeTotal, Math.max(0, freeBytes));
  const usedBytes = Math.max(0, safeTotal - safeFree);
  const usedPercent = Math.round((usedBytes / safeTotal) * 100);

  const barSegments = segments.filter((seg) => seg.onDisk && seg.bytes > 0);
  const barSegmentsSum = barSegments.reduce((sum, seg) => sum + seg.bytes, 0);
  // Keep the filled bar proportional to real used space even on compressed/sparse filesystems
  // where logical directory sums can exceed (total - free).
  const scale =
    barSegmentsSum > usedBytes && barSegmentsSum > 0 ? usedBytes / barSegmentsSum : 1;
  const pct = (bytes: number) =>
    `${Math.min(100, ((bytes * scale) / safeTotal) * 100).toFixed(2)}%`;

  const toneClass =
    freeTone === 'danger'
      ? 'storage-tone--danger'
      : freeTone === 'warning'
        ? 'storage-tone--warning'
        : '';

  return (
    <div className="od-stack" style={{ '--od-gap': '12px' } as React.CSSProperties}>
      <div className="od-row" style={{ justifyContent: 'space-between', flexWrap: 'wrap' }}>
        {titleAs === 'h3' ? (
          <h3 className="t-title">{title}</h3>
        ) : (
          <h2 className="t-h2">{title}</h2>
        )}
        <span
          className={`t-mono ${toneClass}`.trim()}
          data-testid={summaryTestId}
        >
          {`${FormatHelper.formatGb(usedBytes)} / ${FormatHelper.formatGb(safeTotal)} (${usedPercent}%)`}
        </span>
      </div>

      <div
        className="storage-bar"
        role="img"
        aria-label={t('main_settings_storage_disk_aria', {
          used: FormatHelper.formatGb(usedBytes),
          total: FormatHelper.formatGb(safeTotal),
        })}
        data-testid={barTestId}
      >
        {barSegments.map((seg) => (
          <div
            key={seg.id}
            className={`storage-seg storage-seg--${seg.id}`}
            data-segment={seg.id}
            style={{ width: pct(seg.bytes) }}
            title={`${seg.label}: ${FormatHelper.formatGb(seg.bytes)}`}
          />
        ))}
      </div>

      <div className="storage-legend" data-testid={legendTestId}>
        {segments.map((seg) => (
          <span key={seg.id} data-legend={seg.id}>
            <span className="legend-dot" style={{ background: seg.color }} />
            {`${seg.label} `}
            <strong className="t-mono">{FormatHelper.formatGb(seg.bytes)}</strong>
            {!seg.onDisk && seg.separateDiskLabel ? (
              <span className="t-caption">{` (${seg.separateDiskLabel})`}</span>
            ) : null}
          </span>
        ))}
        <span data-legend="free">
          <span className="legend-dot legend-dot--free" />
          {`${t('main_settings_storage_disk_free')} `}
          <strong className={`t-mono ${toneClass}`.trim()}>
            {FormatHelper.formatGb(safeFree)}
          </strong>
        </span>
      </div>
    </div>
  );
}
