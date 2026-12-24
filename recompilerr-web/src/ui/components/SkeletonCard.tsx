export function SkeletonCard() {
  return (
    <div className="skeleton-card" aria-hidden="true">
      <div className="skeleton-block skeleton-card__media" />
      <div className="skeleton-card__body">
        <div className="skeleton-block" style={{ height: '18px', width: '84%' }} />
        <div className="skeleton-block" style={{ height: '14px', width: '52%' }} />
        <div className="skeleton-block" style={{ height: '38px', width: '100%', marginTop: '8px' }} />
      </div>
    </div>
  );
}
