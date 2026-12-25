import { useState } from 'react';
import { useLocation, useNavigate } from 'react-router-dom';
import type { CloudConfig } from '../../../../data/model/CloudConfig';
import type { CloudTestResponse } from '../../../../data/model/CloudTestResponse';
import { useI18n } from '../../../../i18n/useI18n';
import { FormatHelper } from '../../../../util/FormatHelper';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppButton } from '../../../components/AppButton';
import { AppIcon } from '../../../components/AppIcon';
import type { SettingsTarget } from '../SettingsTarget';

const DEFAULT_REDIRECT_URI = 'http://localhost';

export function CloudConnectionCard({
  cloud,
  testLoading,
  testResult,
  isPending,
  onStartOAuth,
  onExchangeOAuth,
  onTestConnection,
  onDisconnect,
}: {
  cloud: CloudConfig;
  testLoading: boolean;
  testResult: CloudTestResponse | null;
  isPending: (target: SettingsTarget) => boolean;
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
  const navigate = useNavigate();
  const { pathname, search, state: locationState } = useLocation();
  // If Google redirected back to this page with ?code=..., it is already filled in
  const returnedCode = new URLSearchParams(search).get('code') ?? '';

  // Null until the user changes it, so that an answer of the server does not replace it
  const [clientIdEdit, setClientIdEdit] = useState<string | null>(null);
  const clientIdInput = clientIdEdit ?? cloud.client_id ?? '';
  const [clientSecretInput, setClientSecretInput] = useState('');
  const [revealSecret, setRevealSecret] = useState(false);
  const [redirectUri, setRedirectUri] = useState(
    returnedCode
      ? (locationState?.oauthRedirectUri ?? `${window.location.origin}${pathname}`)
      : DEFAULT_REDIRECT_URI,
  );
  const [authCodeInput, setAuthCodeInput] = useState(returnedCode);
  const [lastAuthUrl, setLastAuthUrl] = useState<string | null>(null);

  const handleOpenGoogleOAuth = async () => {
    const url = await onStartOAuth({
      client_id: clientIdInput.trim() || undefined,
      client_secret: clientSecretInput.trim() || undefined,
      redirect_uri: redirectUri.trim() || DEFAULT_REDIRECT_URI,
    });
    if (url) {
      // Keeps what was typed in the meantime
      setClientIdEdit((current) => (current === clientIdEdit ? null : current));
      setClientSecretInput((current) => (current === clientSecretInput ? '' : current));
      setLastAuthUrl(url);
      window.open(url, '_blank', 'noopener,noreferrer');
    }
  };

  const handleCompleteOAuth = async () => {
    if (!authCodeInput.trim()) return;
    const ok = await onExchangeOAuth(
      authCodeInput.trim(),
      redirectUri.trim() || DEFAULT_REDIRECT_URI,
    );
    if (ok) {
      setAuthCodeInput((current) => (current === authCodeInput ? '' : current));
      setLastAuthUrl(null);
      if (returnedCode) navigate(pathname, { replace: true }); // the code works only once
    }
  };

  return (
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
          onChange={(e) => setClientIdEdit(e.target.value)}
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
          loading={isPending('cloud-oauth-start')}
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
              loading={testLoading}
              onClick={onTestConnection}
            >
              <span>{t('main_settings_cloud_test_btn')}</span>
            </AppButton>
            <AppButton
              variant="danger"
              size="sm"
              loading={isPending('cloud-disconnect')}
              data-testid={RecompilerrTestTags.MAIN_SETTINGS_CLOUD_DISCONNECT_BTN}
              onClick={onDisconnect}
            >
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
            style={{ minWidth: 'min(200px, 100%)' }}
            type="text"
            aria-describedby="cloud-oauth-code-hint"
            placeholder="http://localhost/?code=4/0A... or the code itself"
            data-testid={RecompilerrTestTags.MAIN_SETTINGS_CLOUD_OAUTH_CODE_INPUT}
            value={authCodeInput}
            onChange={(e) => setAuthCodeInput(e.target.value)}
          />
          <AppButton
            variant="secondary"
            loading={isPending('cloud-oauth-exchange')}
            disabled={!authCodeInput.trim()}
            data-testid={RecompilerrTestTags.MAIN_SETTINGS_CLOUD_OAUTH_EXCHANGE_BTN}
            onClick={() => void handleCompleteOAuth()}
          >
            <span>{t('main_settings_cloud_code_submit_btn')}</span>
          </AppButton>
        </div>
      </div>

      {testResult ? (
        <div className={`info-banner ${testResult.ok ? '' : 'info-banner--error'}`} role="status">
          <div className="od-row" style={{ '--od-gap': '10px', flexWrap: 'wrap' } as React.CSSProperties}>
            <AppIcon name={testResult.ok ? 'checkCircle' : 'alertCircle'} size="16px" />
            <span className="t-caption" style={{ color: 'var(--text-primary)' }}>
              {testResult.message}
            </span>
          </div>
        </div>
      ) : null}
      {testResult?.storage_used_bytes != null && testResult.storage_limit_bytes ? (
        <div className="form-field">
          <label className="form-hint" htmlFor="cloud-quota-meter">
            {t('main_settings_cloud_quota_label', {
              used: FormatHelper.formatGb(testResult.storage_used_bytes),
              total: FormatHelper.formatGb(testResult.storage_limit_bytes),
            })}
          </label>
          <progress
            id="cloud-quota-meter"
            className="quota-meter"
            value={testResult.storage_used_bytes}
            max={testResult.storage_limit_bytes}
          />
        </div>
      ) : null}
    </section>
  );
}
