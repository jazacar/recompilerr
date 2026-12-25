export function SkeletonBlock({
  width = '100%',
  height,
  radius,
}: {
  width?: string;
  height: string;
  radius?: string;
}) {
  return (
    <div
      className="skeleton-block"
      style={{ width, height, maxWidth: '100%', borderRadius: radius }}
    />
  );
}
