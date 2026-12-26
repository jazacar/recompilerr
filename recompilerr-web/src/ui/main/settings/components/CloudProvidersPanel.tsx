import type { AppSettings } from '../../../../data/model/AppSettings';
import type { CloudConfig } from '../../../../data/model/CloudConfig';
import type { CloudOAuthExchangeRequest } from '../../../../data/model/CloudOAuthExchangeRequest';
import type { CloudOAuthStartRequest } from '../../../../data/model/CloudOAuthStartRequest';
import type { CloudOAuthStartResponse } from '../../../../data/model/CloudOAuthStartResponse';
import type { CloudStatusResponse } from '../../../../data/model/CloudStatusResponse';
import type { CloudTestResponse } from '../../../../data/model/CloudTestResponse';
import type { UpdateSettingsRequest } from '../../../../data/model/UpdateSettingsRequest';
import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppIcon } from '../../../components/AppIcon';
import type { SettingsDraft } from '../SettingsDraft';
import type { SettingsTarget } from '../SettingsTarget';
import { CloudConnectionCard } from './CloudConnectionCard';
import { CloudFoldersCard } from './CloudFoldersCard';
import { CloudZipPasswordCard } from './CloudZipPasswordCard';

export function CloudProvidersPanel({
  settings,
  cloud,
  cloudStatus,
  cloudTestLoading,
  cloudTestResult,
  isPending,
  onSave,
  onAdjust,
  onStartOAuth,
  onExchangeOAuth,
  onTestConnection,
  onDisconnect,
}: {
  settings: AppSettings;
  cloud: CloudConfig;
  cloudStatus: CloudStatusResponse | null;
  cloudTestLoading: boolean;
  cloudTestResult: CloudTestResponse | null;
  isPending: (target: SettingsTarget) => boolean;
  onSave: (
    target: SettingsTarget,
    patch: UpdateSettingsRequest,
    toastKey: string,
  ) => Promise<boolean>;
  onAdjust: (draft: SettingsDraft, toastKey?: string) => void;
  onStartOAuth: (params: CloudOAuthStartRequest) => Promise<CloudOAuthStartResponse | null>;
  onExchangeOAuth: (params: CloudOAuthExchangeRequest) => Promise<boolean>;
  onTestConnection: () => void;
  onDisconnect: () => void;
}) {
  const { t } = useI18n();
  const providers = cloudStatus?.providers ?? [];

  return (
    <div
      className="od-stack"
      style={{ '--od-gap': '20px' } as React.CSSProperties}
      data-testid={RecompilerrTestTags.MAIN_SETTINGS_STORAGE_CLOUD_PANEL}
    >
      <section className="panel-card od-stack" style={{ '--od-gap': '16px' } as React.CSSProperties}>
        <div className="od-field">
          <h2 className="t-h2">{t('main_settings_cloud_providers_title')}</h2>
          <span className="t-caption">{t('main_settings_cloud_providers_desc')}</span>
        </div>

        <div
          className="cloud-provider-grid"
          data-testid={RecompilerrTestTags.MAIN_SETTINGS_CLOUD_PROVIDERS}
        >
          {providers.map((prov) => (
            <div
              key={prov.id}
              className={`cloud-provider-card ${prov.connected ? 'is-active' : ''} ${prov.future ? 'is-future' : ''}`}
            >
              <div className="od-row" style={{ justifyContent: 'space-between', flexWrap: 'wrap' }}>
                <div className="od-row" style={{ '--od-gap': '10px' } as React.CSSProperties}>
                  <AppIcon name="cloud" size="18px" />
                  <span className="t-title">{prov.name}</span>
                </div>
                <span className="status-badge" data-tone={prov.connected ? 'ready' : 'idle'}>
                  {prov.connected
                    ? t('common_connected')
                    : prov.future
                      ? t('common_coming_soon')
                      : t('main_settings_cloud_ready_to_connect')}
                </span>
              </div>
              <span className="t-caption" style={{ overflowWrap: 'anywhere' }}>
                {prov.future
                  ? t('main_settings_cloud_provider_future_desc')
                  : prov.account_email || t('main_settings_cloud_gdrive_desc')}
              </span>
            </div>
          ))}
        </div>
      </section>

      <CloudConnectionCard
        cloud={cloud}
        oauthBrokerAvailable={cloudStatus?.oauth_broker_available ?? false}
        testLoading={cloudTestLoading}
        testResult={cloudTestResult}
        isPending={isPending}
        onStartOAuth={onStartOAuth}
        onExchangeOAuth={onExchangeOAuth}
        onTestConnection={onTestConnection}
        onDisconnect={onDisconnect}
      />
      <CloudZipPasswordCard
        cloud={cloud}
        isSaving={isPending('cloud-zip-password')}
        onSave={onSave}
      />
      <CloudFoldersCard
        cloud={cloud}
        retention={settings.retention}
        isSaving={isPending('cloud-folders')}
        onSave={onSave}
        onAdjust={onAdjust}
      />
    </div>
  );
}
