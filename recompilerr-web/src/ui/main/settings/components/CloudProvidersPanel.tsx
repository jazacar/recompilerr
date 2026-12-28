import type { AppSettings } from '../../../../data/model/AppSettings';
import type { CloudConfig } from '../../../../data/model/CloudConfig';
import type { CloudOAuthExchangeRequest } from '../../../../data/model/CloudOAuthExchangeRequest';
import type { CloudOAuthStartRequest } from '../../../../data/model/CloudOAuthStartRequest';
import type { CloudOAuthStartResponse } from '../../../../data/model/CloudOAuthStartResponse';
import type { CloudStatusResponse } from '../../../../data/model/CloudStatusResponse';
import type { CloudProviderId } from '../../../../data/model/CloudProviderId';
import type { CloudTestResponse } from '../../../../data/model/CloudTestResponse';
import type { UpdateSettingsRequest } from '../../../../data/model/UpdateSettingsRequest';
import type { WebdavConnectRequest } from '../../../../data/model/WebdavConnectRequest';
import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import type { SettingsDraft } from '../SettingsDraft';
import type { SettingsTarget } from '../SettingsTarget';
import type { WebdavTestOutcome } from '../WebdavTestOutcome';
import { CloudConnectionCard } from './CloudConnectionCard';
import { CloudFoldersCard } from './CloudFoldersCard';
import { CloudProviderCard } from './CloudProviderCard';
import { CloudZipPasswordCard } from './CloudZipPasswordCard';
import { SavedConnectionCard } from './SavedConnectionCard';
import { StorageRetentionSetting } from './StorageRetentionSetting';
import { WebdavConnectionCard } from './WebdavConnectionCard';
import { WebdavEncryptionCard } from './WebdavEncryptionCard';

export function CloudProvidersPanel({
  settings,
  cloud,
  cloudStatus,
  shownProvider,
  cloudTestLoading,
  cloudTestResult,
  webdavOutcome,
  isPending,
  onShowProvider,
  onSave,
  onAdjust,
  onStartOAuth,
  onExchangeOAuth,
  onTestConnection,
  onDisconnect,
  onConnectWebdav,
  onCancelWebdavConnect,
  onDismissWebdavOutcome,
}: {
  settings: AppSettings;
  cloud: CloudConfig;
  cloudStatus: CloudStatusResponse | null;
  /** The one whose settings are open. It can be another than the active one. */
  shownProvider: CloudProviderId;
  cloudTestLoading: boolean;
  cloudTestResult: CloudTestResponse | null;
  webdavOutcome: WebdavTestOutcome | null;
  isPending: (target: SettingsTarget) => boolean;
  onShowProvider: (provider: CloudProviderId) => void;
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
  onConnectWebdav: (req: WebdavConnectRequest) => Promise<boolean>;
  onCancelWebdavConnect: () => void;
  onDismissWebdavOutcome: () => void;
}) {
  const { t } = useI18n();
  const providers = cloudStatus?.providers ?? [];
  const canChoose = providers.filter((prov) => prov.enabled).length > 1;
  const isShownActive = cloud.active_provider === shownProvider;
  const shown = providers.find((prov) => prov.id === shownProvider);
  const active = providers.find((prov) => prov.id === cloud.active_provider);

  return (
    <div
      className="od-stack"
      style={{ '--od-gap': '20px' } as React.CSSProperties}
      data-testid={RecompilerrTestTags.MAIN_SETTINGS_STORAGE_CLOUD_PANEL}
    >
      <section className="panel-card od-stack" style={{ '--od-gap': '16px' } as React.CSSProperties}>
        <div className="od-field">
          <h2 className="t-h2">{t('main_settings_cloud_providers_title')}</h2>
          <span className="t-caption">
            {t(
              canChoose
                ? 'main_settings_cloud_providers_desc_choose'
                : 'main_settings_cloud_providers_desc',
            )}
          </span>
        </div>

        <div
          className="cloud-provider-grid"
          data-testid={RecompilerrTestTags.MAIN_SETTINGS_CLOUD_PROVIDERS}
        >
          {providers.map((prov) => (
            <CloudProviderCard
              key={prov.id}
              provider={prov}
              isShown={prov.id === shownProvider}
              onShow={canChoose && prov.enabled ? () => onShowProvider(prov.id) : undefined}
            />
          ))}
        </div>
      </section>

      {!isShownActive && shown?.has_connection ? (
        <SavedConnectionCard
          providerName={shown.name}
          isSaving={isPending('cloud-provider')}
          onUse={() =>
            void onSave(
              'cloud-provider',
              { cloud_active_provider: shownProvider },
              'main_settings_cloud_toast_provider_changed',
            )
          }
        />
      ) : null}

      {shownProvider === 'webdav' ? (
        <>
          <WebdavConnectionCard
            cloud={cloud}
            hasSavedPassword={isShownActive ? cloud.connected : Boolean(shown?.has_connection)}
            activeProviderName={
              !isShownActive && cloud.storage_backend === 'cloud' ? (active?.name ?? null) : null
            }
            outcome={webdavOutcome}
            testLoading={cloudTestLoading}
            isPending={isPending}
            onConnect={onConnectWebdav}
            onCancelTest={onCancelWebdavConnect}
            onDismissOutcome={onDismissWebdavOutcome}
            onTestConnection={onTestConnection}
            onDisconnect={onDisconnect}
          >
            {cloud.webdav ? (
              <WebdavEncryptionCard
                cloud={cloud}
                webdav={cloud.webdav}
                isPending={isPending}
                onSave={onSave}
              />
            ) : null}
          </WebdavConnectionCard>
          <section className="panel-card">
            <StorageRetentionSetting retention={settings.retention} onAdjust={onAdjust} />
          </section>
        </>
      ) : (
        <>
          <CloudConnectionCard
            cloud={isShownActive ? cloud : { ...cloud, connected: false }}
            oauthBrokerAvailable={cloudStatus?.oauth_broker_available ?? false}
            testLoading={cloudTestLoading}
            testResult={isShownActive ? cloudTestResult : null}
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
        </>
      )}
    </div>
  );
}
