import { useI18n } from '../../i18n/useI18n';

export function BrandLogo({
  height = 34,
  className = '',
}: {
  height?: number;
  className?: string;
}) {
  const { t } = useI18n();
  const appName = t('common_app_name');

  return (
    <>
      <img
        className={['logo-for-dark', className].filter(Boolean).join(' ')}
        src="/assets/brand/logo-dark.svg"
        alt={appName}
        height={height}
      />
      <img
        className={['logo-for-light', className].filter(Boolean).join(' ')}
        src="/assets/brand/logo-light.svg"
        alt={appName}
        height={height}
      />
    </>
  );
}
