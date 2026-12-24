import { useEffect, useState } from 'react';
import type { AppSettings } from '../../../../data/model/AppSettings';
import type { CloudStatusResponse } from '../../../../data/model/CloudStatusResponse';
import type { CloudTestResponse } from '../../../../data/model/CloudTestResponse';
import type { StorageBackendMode } from '../../../../data/model/StorageBackendMode';
import type { UpdateSettingsRequest } from '../../../../data/model/UpdateSettingsRequest';
import { useI18n } from '../../../../i18n/useI18n';
import { FormatHelper } from '../../../../util/FormatHelper';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppButton } from '../../../components/AppButton';
import { AppIcon } from '../../../components/AppIcon';

export function CloudSettingsTab({
  settings,
  cloudStatus,
  cloudTestLoading,
  cloudTestResult,
  cloudAuthLoading,
  onSavePatch,
  onStartOAuth,
  onExchangeOAuth,
  onTestConnection,
  onDisconnect,
}: {
  settings: AppSettings;
  cloudStatus: CloudStatusResponse | null;
  cloudTestLoading: boolean;
  cloudTestResult: CloudTestResponse | null;
  cloudAuthLoading: boolean;
  onSavePatch: (patch: UpdateSettingsRequest, toastKey?: string) => void;
  onStartOAuth: (params: {
    client_id?: string;
    client_secret?: string;
    redirect_uri?: string;
  }) => Promise<string | null>;
  onExchangeOAuth: (code: string, redirectUri: string) => Promise<boolean>;
  onTestConnection: () => void;
  onDisconnect: () => void;
}) {
  const { t } = useI18n();
  const cloud = settings.cloud ?? {
    storage_backend: 'local' as StorageBackendMode,
    active_provider: 'google_drive' as const,
    connected: false,
    account_email: null,
    client_id: '',
    client_secret_set: false,
    client_secret_masked: null,
    refresh_token_set: false,
    zip_password_set: false,
    zip_password_masked: null,
    roms_folder_name: 'Recompilerr/roms',
    builds_folder_name: 'Recompilerr/builds',
    exports_folder_name: 'Recompilerr/downloads',
  };

  const [clientIdInput, setClientIdInput] = useState(cloud.client_id ?? '');
  const [clientSecretInput, setClientSecretInput] = useState('');
  const [revealSecret, setRevealSecret] = useState(false);
  const [redirectUri, setRedirectUri] = useState('http://localhost');
  const [authCodeInput, setAuthCodeInput] = useState('');
  const [lastAuthUrl, setLastAuthUrl] = useState<string | null>(null);

  const [zipPasswordInput, setZipPasswordInput] = useState('');
  const [revealZipPw, setRevealZipPw] = useState(false);

  const [romsFolder, setRomsFolder] = useState(cloud.roms_folder_name || 'Recompilerr/roms');
  const [buildsFolder, setBuildsFolder] = useState(cloud.builds_folder_name || 'Recompilerr/builds');
  const [exportsFolder, setExportsFolder] = useState(
    cloud.exports_folder_name || 'Recompilerr/downloads',
  );

  useEffect(() => {
    setClientIdInput(cloud.client_id ?? '');
    setRomsFolder(cloud.roms_folder_name || 'Recompilerr/roms');
    setBuildsFolder(cloud.builds_folder_name || 'Recompilerr/builds');
    setExportsFolder(cloud.exports_folder_name || 'Recompilerr/downloads');
  }, [cloud.client_id, cloud.roms_folder_name, cloud.builds_folder_name, cloud.exports_folder_name]);

  // If Google redirected back to this page with ?code=..., prefill automatically
  useEffect(() => {
    const params = new URLSearchParams(window.location.search);
    const code = params.get('code');
    if (code && !authCodeInput) {
      setAuthCodeInput(code);
      setRedirectUri(`${window.location.origin}${window.location.pathname}`);
    }
  }, [authCodeInput]);

  const providers = cloudStatus?.providers ?? [
    {
      id: 'google_drive' as const,
      name: 'Google Drive',
      short_name: 'Drive',
      enabled: true,
      future: false,
      connected: cloud.connected,
      account_email: cloud.account_email,
      supports_primary_storage: true,
      supports_direct_transfer: true,
    },
    {
      id: 'dropbox' as const,
      name: 'Dropbox',
      short_name: 'Dropbox',
      enabled: false,
      future: true,
      connected: false,
      account_email: null,
      supports_primary_storage: false,
      supports_direct_transfer: false,
    },
    {
      id: 'onedrive' as const,
      name: 'OneDrive',
      short_name: 'OneDrive',
      enabled: false,
      future: true,
      connected: false,
      account_email: null,
      supports_primary_storage: false,
      supports_direct_transfer: false,
    },
  ];

  const handleOpenGoogleOAuth = async () => {
    const url = await onStartOAuth({
      client_id: clientIdInput.trim() || undefined,
      client_secret: clientSecretInput.trim() || undefined,
      redirect_uri: redirectUri.trim() || 'http://localhost',
    });
    if (url) {
      setClientSecretInput('');
      setLastAuthUrl(url);
      window.open(url, '_blank', 'noopener,noreferrer');
    }
  };

  const handleCompleteOAuth = async () => {
    if (!authCodeInput.trim()) return;
    const ok = await onExchangeOAuth(authCodeInput.trim(), redirectUri.trim() || 'http://localhost');
    if (ok) {
      setAuthCodeInput('');
      setLastAuthUrl(null);
    }
  };

  const canEnableCloudPrimary = cloud.connected && cloud.zip_password_set;

  return (
    <>
      <section className="panel-card od-stack" style={{ '--od-gap': '16px' } as React.CSSProperties}>
        <div className="od-row" style={{ justifyContent: 'space-between', flexWrap: 'wrap' }}>
          <div className="od-field">
            <h2 className="t-h2">{t('main_settings_cloud_providers_title')}</h2>
            <span className="t-caption">{t('main_settings_cloud_providers_desc')}</span>
          </div>
          <span className="status-badge" data-tone={cloud.connected ? 'ready' : 'idle'}>
            <AppIcon name={cloud.connected ? 'checkCircle' : 'cloud'} size="13px" />
            <span>
              {cloud.connected
                ? cloud.account_email || t('common_connected')
                : t('common_not_configured')}
            </span>
          </span>
        </div>

        <div
          className="cloud-provider-grid"
          data-testid={RecompilerrTestTags.MAIN_SETTINGS_CLOUD_PROVIDERS}
        >
          {providers.map((prov) => (
            <div
              key={prov.id}
              className={`cloud-provider-card ${prov.enabled && !prov.future ? 'is-active' : 'is-future'}`}
            >
              <div className="od-row" style={{ justifyContent: 'space-between' }}>
                <div className="od-row" style={{ '--od-gap': '10px' } as React.CSSProperties}>
                  <AppIcon name="cloud" size="18px" />
                  <span className="t-title">{prov.name}</span>
                </div>
                <span
                  className="status-badge"
                  data-tone={prov.connected ? 'ready' : prov.future ? 'idle' : 'working'}
                >
                  {prov.connected
                    ? t('common_connected')
                    : prov.future
                      ? t('common_coming_soon')
                      : t('main_settings_cloud_ready_to_connect')}
                </span>
              </div>
              <span className="t-caption">
                {prov.future
                  ? t('main_settings_cloud_provider_future_desc')
                  : prov.account_email || t('main_settings_cloud_gdrive_desc')}
              </span>
            </div>
          ))}
        </div>
      </section>

      <section className="panel-card od-stack" style={{ '--od-gap': '16px' } as React.CSSProperties}>
        <div className="od-field">
          <h2 className="t-h2">{t('main_settings_cloud_oauth_title')}</h2>
          <span className="t-caption">{t('main_settings_cloud_oauth_desc')}</span>
        </div>

        <div className="form-field">
          <label className="form-label" htmlFor="cloud-client-id-input">
            {t('main_settings_cloud_client_id_label')}
          </label>
          <input
            id="cloud-client-id-input"
            className="form-input t-mono"
            type="text"
            placeholder="1234567890-xxxx.apps.googleusercontent.com"
            data-testid={RecompilerrTestTags.MAIN_SETTINGS_CLOUD_CLIENT_ID}
            value={clientIdInput}
            onChange={(e) => setClientIdInput(e.target.value)}
          />
        </div>

        <div className="form-field">
          <label className="form-label" htmlFor="cloud-client-secret-input">
            {t('main_settings_cloud_client_secret_label')}
          </label>
          <div className="form-input-wrap">
            <input
              id="cloud-client-secret-input"
              className="form-input t-mono"
              type={revealSecret ? 'text' : 'password'}
              placeholder={
                cloud.client_secret_set
                  ? cloud.client_secret_masked || '••••••••'
                  : 'GOCSPX-...'
              }
              data-testid={RecompilerrTestTags.MAIN_SETTINGS_CLOUD_CLIENT_SECRET}
              value={clientSecretInput}
              onChange={(e) => setClientSecretInput(e.target.value)}
            />
            <button
              type="button"
              className="form-input-action"
              aria-label={t('main_settings_ai_reveal_token_aria')}
              onClick={() => setRevealSecret((prev) => !prev)}
            >
              <AppIcon name={revealSecret ? 'eyeOff' : 'eye'} size="16px" />
            </button>
          </div>
        </div>

        <div className="form-field">
          <label className="form-label" htmlFor="cloud-redirect-uri-input">
            {t('main_settings_cloud_redirect_uri_label')}
          </label>
          <span id="cloud-redirect-uri-hint" className="form-hint">
            {t('main_settings_cloud_redirect_uri_hint')}
          </span>
          <input
            id="cloud-redirect-uri-input"
            className="form-input t-mono"
            type="text"
            aria-describedby="cloud-redirect-uri-hint"
            value={redirectUri}
            onChange={(e) => setRedirectUri(e.target.value)}
          />
        </div>

        <div className="od-cluster" style={{ '--od-gap': '10px' } as React.CSSProperties}>
          <AppButton
            variant="primary"
            icon="externalLink"
            iconSize="14px"
            loading={cloudAuthLoading}
            disabled={!clientIdInput.trim()}
            data-testid={RecompilerrTestTags.MAIN_SETTINGS_CLOUD_OAUTH_START_BTN}
            onClick={() => void handleOpenGoogleOAuth()}
          >
            <span>{t('main_settings_cloud_oauth_start_btn')}</span>
          </AppButton>

          {cloud.connected ? (
            <>
              <AppButton
                variant="secondary"
                icon="sparkles"
                iconSize="14px"
                loading={cloudTestLoading}
                onClick={onTestConnection}
              >
                <span>{t('main_settings_cloud_test_btn')}</span>
              </AppButton>
              <AppButton variant="danger" size="sm" onClick={onDisconnect}>
                <span>{t('main_settings_cloud_disconnect_btn')}</span>
              </AppButton>
            </>
          ) : null}
        </div>

        {lastAuthUrl ? (
          <div className="info-banner" role="status">
            <span className="t-caption">
              {t('main_settings_cloud_oauth_opened_hint')}{' '}
              <a
                href={lastAuthUrl}
                target="_blank"
                rel="noopener noreferrer"
                style={{ color: 'var(--brand-text)', textDecoration: 'underline' }}
              >
                {t('main_settings_cloud_oauth_reopen_link')}
              </a>
            </span>
          </div>
        ) : null}

        <div className="form-field">
          <label className="form-label" htmlFor="cloud-oauth-code-input">
            {t('main_settings_cloud_code_label')}
          </label>
          <span id="cloud-oauth-code-hint" className="form-hint">
            {t('main_settings_cloud_code_hint')}
          </span>
          <div className="od-row" style={{ '--od-gap': '10px', flexWrap: 'wrap' } as React.CSSProperties}>
            <input
              id="cloud-oauth-code-input"
              className="form-input t-mono od-fill"
              type="text"
              aria-describedby="cloud-oauth-code-hint"
              placeholder="http://localhost/?code=4/0A... or the code itself"
              data-testid={RecompilerrTestTags.MAIN_SETTINGS_CLOUD_OAUTH_CODE_INPUT}
              value={authCodeInput}
              onChange={(e) => setAuthCodeInput(e.target.value)}
            />
            <AppButton
              variant="secondary"
              loading={cloudAuthLoading}
              disabled={!authCodeInput.trim()}
              data-testid={RecompilerrTestTags.MAIN_SETTINGS_CLOUD_OAUTH_EXCHANGE_BTN}
              onClick={() => void handleCompleteOAuth()}
            >
              <span>{t('main_settings_cloud_code_submit_btn')}</span>
            </AppButton>
          </div>
        </div>

        {cloudTestResult ? (
          <div
            className={`info-banner ${cloudTestResult.ok ? '' : 'info-banner--error'}`}
            role="status"
          >
            <div className="od-row" style={{ '--od-gap': '10px', flexWrap: 'wrap' } as React.CSSProperties}>
              <AppIcon name={cloudTestResult.ok ? 'checkCircle' : 'alertCircle'} size="16px" />
              <span className="t-caption" style={{ color: 'var(--text-primary)' }}>
                {cloudTestResult.message}
                {cloudTestResult.storage_used_bytes != null &&
                cloudTestResult.storage_limit_bytes != null
                  ? ` · ${FormatHelper.formatGb(cloudTestResult.storage_used_bytes)} / ${FormatHelper.formatGb(cloudTestResult.storage_limit_bytes)}`
                  : ''}
              </span>
            </div>
          </div>
        ) : null}
      </section>

      <section className="panel-card od-stack" style={{ '--od-gap': '16px' } as React.CSSProperties}>
        <div className="od-row" style={{ justifyContent: 'space-between', flexWrap: 'wrap' }}>
          <div className="od-row" style={{ '--od-gap': '10px' } as React.CSSProperties}>
            <AppIcon name="lock" size="18px" />
            <div className="od-field">
              <h2 className="t-h2">{t('main_settings_cloud_zip_pw_title')}</h2>
              <span className="t-caption">{t('main_settings_cloud_zip_pw_desc')}</span>
            </div>
          </div>
          <span className="status-badge" data-tone={cloud.zip_password_set ? 'ready' : 'update'}>
            <span>
              {cloud.zip_password_set
                ? t('main_settings_cloud_zip_pw_set')
                : t('main_settings_cloud_zip_pw_missing')}
            </span>
          </span>
        </div>

        <div className="form-field">
          <label className="form-label" htmlFor="cloud-zip-password-input">
            {t('main_settings_cloud_zip_pw_label')}
          </label>
          <div className="od-row" style={{ '--od-gap': '10px', flexWrap: 'wrap' } as React.CSSProperties}>
            <div className="form-input-wrap od-fill">
              <input
                id="cloud-zip-password-input"
                className="form-input t-mono"
                type={revealZipPw ? 'text' : 'password'}
                placeholder={
                  cloud.zip_password_set
                    ? cloud.zip_password_masked || '••••••••'
                    : t('main_settings_cloud_zip_pw_placeholder')
                }
                data-testid={RecompilerrTestTags.MAIN_SETTINGS_CLOUD_ZIP_PW_INPUT}
                value={zipPasswordInput}
                onChange={(e) => setZipPasswordInput(e.target.value)}
              />
              <button
                type="button"
                className="form-input-action"
                aria-label={t('main_settings_ai_reveal_token_aria')}
                onClick={() => setRevealZipPw((prev) => !prev)}
              >
                <AppIcon name={revealZipPw ? 'eyeOff' : 'eye'} size="16px" />
              </button>
            </div>
            <AppButton
              variant="secondary"
              disabled={zipPasswordInput.trim().length < 4}
              data-testid={RecompilerrTestTags.MAIN_SETTINGS_CLOUD_ZIP_PW_SAVE}
              onClick={() => {
                onSavePatch(
                  { cloud_zip_password: zipPasswordInput.trim() },
                  'main_settings_cloud_toast_saved',
                );
                setZipPasswordInput('');
              }}
            >
              <span>{t('common_save')}</span>
            </AppButton>
          </div>
        </div>
      </section>

      <section className="panel-card od-stack" style={{ '--od-gap': '16px' } as React.CSSProperties}>
        <div className="od-field">
          <h2 className="t-h2">{t('main_settings_cloud_mode_title')}</h2>
          <span className="t-caption">{t('main_settings_cloud_mode_desc')}</span>
        </div>

        <div className="cloud-mode-grid">
          <button
            type="button"
            className="cloud-mode-card"
            aria-pressed={cloud.storage_backend === 'local'}
            data-testid={RecompilerrTestTags.MAIN_SETTINGS_CLOUD_BACKEND_LOCAL}
            onClick={() =>
              onSavePatch({ cloud_storage_backend: 'local' }, 'main_settings_cloud_toast_saved')
            }
          >
            <div className="od-row" style={{ justifyContent: 'space-between', width: '100%' }}>
              <span className="od-row" style={{ '--od-gap': '8px' } as React.CSSProperties}>
                <AppIcon name="hardDrive" size="18px" />
                <strong className="t-title">{t('main_settings_cloud_mode_local_title')}</strong>
              </span>
              {cloud.storage_backend === 'local' ? (
                <span className="status-badge" data-tone="ready">
                  {t('main_settings_cloud_mode_active')}
                </span>
              ) : null}
            </div>
            <span className="t-caption">{t('main_settings_cloud_mode_local_desc')}</span>
          </button>

          <button
            type="button"
            className="cloud-mode-card"
            aria-pressed={cloud.storage_backend === 'cloud'}
            disabled={!canEnableCloudPrimary}
            data-testid={RecompilerrTestTags.MAIN_SETTINGS_CLOUD_BACKEND_CLOUD}
            onClick={() =>
              onSavePatch({ cloud_storage_backend: 'cloud' }, 'main_settings_cloud_toast_saved')
            }
          >
            <div className="od-row" style={{ justifyContent: 'space-between', width: '100%' }}>
              <span className="od-row" style={{ '--od-gap': '8px' } as React.CSSProperties}>
                <AppIcon name="cloud" size="18px" />
                <strong className="t-title">{t('main_settings_cloud_mode_cloud_title')}</strong>
              </span>
              {cloud.storage_backend === 'cloud' ? (
                <span className="status-badge" data-tone="ready">
                  {t('main_settings_cloud_mode_active')}
                </span>
              ) : null}
            </div>
            <span className="t-caption">
              {canEnableCloudPrimary
                ? t('main_settings_cloud_mode_cloud_desc')
                : t('main_settings_cloud_mode_cloud_prereq')}
            </span>
          </button>
        </div>

        <div className="od-stack" style={{ '--od-gap': '12px' } as React.CSSProperties}>
          <span className="form-label">{t('main_settings_cloud_folders_title')}</span>
          <div className="quota-grid">
            <div className="form-field">
              <label className="form-hint" htmlFor="cloud-roms-folder">
                {t('main_settings_cloud_folder_roms')}
              </label>
              <input
                id="cloud-roms-folder"
                className="form-input t-mono"
                value={romsFolder}
                onChange={(e) => setRomsFolder(e.target.value)}
              />
            </div>
            <div className="form-field">
              <label className="form-hint" htmlFor="cloud-builds-folder">
                {t('main_settings_cloud_folder_builds')}
              </label>
              <input
                id="cloud-builds-folder"
                className="form-input t-mono"
                value={buildsFolder}
                onChange={(e) => setBuildsFolder(e.target.value)}
              />
            </div>
            <div className="form-field">
              <label className="form-hint" htmlFor="cloud-exports-folder">
                {t('main_settings_cloud_folder_exports')}
              </label>
              <input
                id="cloud-exports-folder"
                className="form-input t-mono"
                value={exportsFolder}
                onChange={(e) => setExportsFolder(e.target.value)}
              />
            </div>
          </div>
          <div>
            <AppButton
              variant="secondary"
              size="sm"
              onClick={() =>
                onSavePatch(
                  {
                    cloud_roms_folder_name: romsFolder.trim(),
                    cloud_builds_folder_name: buildsFolder.trim(),
                    cloud_exports_folder_name: exportsFolder.trim(),
                  },
                  'main_settings_cloud_toast_saved',
                )
              }
            >
              <span>{t('main_settings_cloud_folders_save')}</span>
            </AppButton>
          </div>
        </div>
      </section>
    </>
  );
}
