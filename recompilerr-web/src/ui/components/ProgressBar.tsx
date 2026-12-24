export function ProgressBar({
  value,
  indeterminate = false,
  thick = false,
  ready = false,
  ariaLabel,
}: {
  value: number;
  indeterminate?: boolean;
  thick?: boolean;
  ready?: boolean;
  ariaLabel?: string;
}) {
  const clamped = Math.max(0, Math.min(100, Math.round(value)));
  const classes = [
    'progress-bar',
    thick ? 'progress-bar--thick' : '',
    indeterminate ? 'progress-bar--indeterminate' : '',
  ]
    .filter(Boolean)
    .join(' ');

  return (
    <div
      className={classes}
      role="progressbar"
      aria-label={ariaLabel}
      aria-valuenow={indeterminate ? undefined : clamped}
      aria-valuemin={0}
      aria-valuemax={100}
    >
      <div
        className={`progress-bar__fill ${ready ? 'progress-bar__fill--ready' : ''}`}
        style={{ width: `${indeterminate ? 40 : clamped}%` }}
      />
    </div>
  );
}
