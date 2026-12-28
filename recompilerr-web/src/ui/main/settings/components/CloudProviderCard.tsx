import type { CloudProviderInfo } from '../../../../data/model/CloudProviderInfo';
import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppIcon } from '../../../components/AppIcon';

/** With `onShow` it is a button that opens the settings of the provider, without connecting it. */
export function CloudProviderCard({
  provider,
  isShown = false,
  onShow,
}: {
  provider: CloudProviderInfo;
  isShown?: boolean;
  onShow?: () => void;
}) {
  const { t } = useI18n();
  const className = `cloud-provider-card ${provider.connected ? 'is-active' : ''} ${provider.future ? 'is-future' : ''}`;

  const status = provider.connected
    ? t('common_connected')
    : provider.future
      ? t('common_coming_soon')
      : provider.has_connection
        ? t('main_settings_cloud_saved_connection')
        : t('main_settings_cloud_ready_to_connect');
  const description = provider.future
    ? t('main_settings_cloud_provider_future_desc')
    : provider.account_email ||
      t(provider.id === 'webdav' ? 'main_settings_webdav_desc' : 'main_settings_cloud_gdrive_desc');

  const content = (
    <>
      <span className="od-row" style={{ justifyContent: 'space-between', flexWrap: 'wrap' }}>
        <span className="od-row" style={{ '--od-gap': '10px' } as React.CSSProperties}>
          <AppIcon name="cloud" size="18px" />
          <span className="t-title">{provider.name}</span>
        </span>
        <span className="status-badge" data-tone={provider.connected ? 'ready' : 'idle'}>
          {status}
        </span>
      </span>
      <span className="t-caption" style={{ overflowWrap: 'anywhere' }}>
        {description}
      </span>
    </>
  );

  if (!onShow) return <div className={className}>{content}</div>;
  return (
    <button
      type="button"
      className={className}
      aria-pressed={isShown}
      data-testid={`${RecompilerrTestTags.MAIN_SETTINGS_CLOUD_PROVIDER_PREFIX}${provider.id}`}
      onClick={onShow}
    >
      {content}
    </button>
  );
}
