import { useEffect, useRef, useState } from 'react';
import { useLocation, useNavigate } from 'react-router-dom';
import type { CloudConfig } from '../../../../data/model/CloudConfig';
import type { CloudOAuthExchangeRequest } from '../../../../data/model/CloudOAuthExchangeRequest';
import type { CloudOAuthStartRequest } from '../../../../data/model/CloudOAuthStartRequest';
import type { CloudOAuthStartResponse } from '../../../../data/model/CloudOAuthStartResponse';
import type { CloudTestResponse } from '../../../../data/model/CloudTestResponse';
import { useI18n } from '../../../../i18n/useI18n';
import { FormatHelper } from '../../../../util/FormatHelper';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppButton } from '../../../components/AppButton';
import { AppIcon } from '../../../components/AppIcon';
import type { SettingsTarget } from '../SettingsTarget';
import { CloudCustomOAuthSection } from './CloudCustomOAuthSection';

const DEFAULT_REDIRECT_URI = 'http://localhost';

interface PendingBrokerAuth {
  authUrl: string;
  state: string;
  brokerOrigin: string | null;
}

function readBrokerHandoffFromLocation(search: string, hash: string): {
  handoffToken: string;
  state: string;
} {
  const hashParams = new URLSearchParams(hash.startsWith('#') ? hash.slice(1) : hash);
  const searchParams = new URLSearchParams(search);
  const handoffToken =
    hashParams.get('gdrive_handoff') ?? searchParams.get('gdrive_handoff') ?? '';
  const state = hashParams.get('gdrive_state') ?? searchParams.get('gdrive_state') ?? '';
  return { handoffToken: handoffToken.trim(), state: state.trim() };
}

export function CloudConnectionCard({
  cloud,
  oauthBrokerAvailable,
  testLoading,
  testResult,
  isPending,
  onStartOAuth,
  onExchangeOAuth,
  onTestConnection,
  onDisconnect,
}: {
  cloud: CloudConfig;
  oauthBrokerAvailable: boolean;
  testLoading: boolean;
  testResult: CloudTestResponse | null;
  isPending: (target: SettingsTarget) => boolean;
  onStartOAuth: (params: CloudOAuthStartRequest) => Promise<CloudOAuthStartResponse | null>;
  onExchangeOAuth: (params: CloudOAuthExchangeRequest) => Promise<boolean>;
  onTestConnection: () => void;
  onDisconnect: () => void;
}) {
  const { t } = useI18n();
  const navigate = useNavigate();
  const { pathname, search, hash, state: locationState } = useLocation();
  // If Google redirected back to this page with ?code=..., it is already filled in
  const returnedCode = new URLSearchParams(search).get('code') ?? '';
  const initialRedirectUri = returnedCode
    ? (locationState?.oauthRedirectUri ?? `${window.location.origin}${pathname}`)
    : DEFAULT_REDIRECT_URI;
  const returnedBrokerHandoff = readBrokerHandoffFromLocation(search, hash);

  const [pendingBroker, setPendingBroker] = useState<PendingBrokerAuth | null>(null);
  const [brokerHandoffInput, setBrokerHandoffInput] = useState(returnedBrokerHandoff.handoffToken);
  const [brokerNotice, setBrokerNotice] = useState<string | null>(null);
  const autoRedeemedRef = useRef<string | null>(null);

  useEffect(() => {
    if (!oauthBrokerAvailable || !returnedBrokerHandoff.handoffToken) return;
    if (autoRedeemedRef.current === returnedBrokerHandoff.handoffToken) return;
    autoRedeemedRef.current = returnedBrokerHandoff.handoffToken;
    void onExchangeOAuth({
      mode: 'broker',
      handoff_token: returnedBrokerHandoff.handoffToken,
      state: returnedBrokerHandoff.state || undefined,
    }).then((ok) => {
      if (ok) {
        setBrokerHandoffInput('');
        setPendingBroker(null);
      }
      navigate(pathname, { replace: true });
    });
  }, [
    navigate,
    oauthBrokerAvailable,
    onExchangeOAuth,
    pathname,
    returnedBrokerHandoff.handoffToken,
    returnedBrokerHandoff.state,
  ]);

  useEffect(() => {
    if (!pendingBroker?.brokerOrigin) return;

    const handleMessage = (event: MessageEvent) => {
      if (event.origin !== pendingBroker.brokerOrigin) return;
      const data = event.data as
        | { type?: string; handoff_token?: string; state?: string; error?: string }
        | null
        | undefined;
      if (!data || typeof data !== 'object') return;

      if (data.type === 'recompilerr:gdrive-oauth-error' && data.state === pendingBroker.state) {
        setPendingBroker(null);
        setBrokerNotice(t('main_settings_cloud_broker_cancelled'));
        return;
      }

      if (
        data.type === 'recompilerr:gdrive-oauth-handoff' &&
        typeof data.handoff_token === 'string' &&
        data.handoff_token.trim() &&
        data.state === pendingBroker.state
      ) {
        const token = data.handoff_token.trim();
        const state = data.state;
        setPendingBroker(null);
        setBrokerNotice(null);
        void onExchangeOAuth({
          mode: 'broker',
          handoff_token: token,
          state,
        });
      }
    };

    window.addEventListener('message', handleMessage);
    return () => window.removeEventListener('message', handleMessage);
  }, [onExchangeOAuth, pendingBroker, t]);

  const handleStartBrokerSignIn = async () => {
    setBrokerNotice(null);
    const returnUrl = `${window.location.origin}${pathname}`;
    const res = await onStartOAuth({
      mode: 'broker',
      return_url: returnUrl,
      handoff_mode: 'popup',
    });
    if (!res?.auth_url) return;

    setPendingBroker({
      authUrl: res.auth_url,
      state: res.state,
      brokerOrigin: res.broker_origin ?? null,
    });
    const popup = window.open(
      res.auth_url,
      'recompilerr_gdrive_oauth',
      'popup=yes,width=560,height=680',
    );
    if (!popup) {
      setBrokerNotice(t('main_settings_cloud_broker_popup_blocked'));
    }
  };

  const handleCompleteBrokerHandoff = async () => {
    if (!brokerHandoffInput.trim()) return;
    const ok = await onExchangeOAuth({
      mode: 'broker',
      handoff_token: brokerHandoffInput.trim(),
      state: pendingBroker?.state,
    });
    if (ok) {
      setBrokerHandoffInput('');
      setPendingBroker(null);
      setBrokerNotice(null);
    }
  };

  return (
    <section className="panel-card od-stack" style={{ '--od-gap': '16px' } as React.CSSProperties}>
      <div className="od-field">
        <div
          className="od-row"
          style={{ justifyContent: 'space-between', flexWrap: 'wrap', '--od-gap': '8px' } as React.CSSProperties}
        >
          <h2 className="t-h2">{t('main_settings_cloud_oauth_title')}</h2>
          {cloud.connected ? (
            <span className="status-badge" data-tone="ready">
              {cloud.oauth_mode === 'broker'
                ? t('main_settings_cloud_mode_badge_broker')
                : t('main_settings_cloud_mode_badge_custom')}
            </span>
          ) : null}
        </div>
        <span className="t-caption">
          {oauthBrokerAvailable
            ? t('main_settings_cloud_broker_desc')
            : t('main_settings_cloud_oauth_desc')}
        </span>
      </div>

      {oauthBrokerAvailable ? (
        <>
          <div className="od-cluster" style={{ '--od-gap': '10px' } as React.CSSProperties}>
            <AppButton
              variant="primary"
              icon="cloud"
              iconSize="15px"
              loading={isPending('cloud-oauth-start') || isPending('cloud-oauth-exchange')}
              data-testid={RecompilerrTestTags.MAIN_SETTINGS_CLOUD_BROKER_START_BTN}
              onClick={() => void handleStartBrokerSignIn()}
            >
              <span>
                {cloud.connected
                  ? t('main_settings_cloud_broker_reconnect_btn')
                  : t('main_settings_cloud_broker_start_btn')}
              </span>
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

          {brokerNotice ? (
            <div className="info-banner" role="status">
              <span className="t-caption">{brokerNotice}</span>
            </div>
          ) : null}

          {pendingBroker ? (
            <div className="od-stack" style={{ '--od-gap': '12px' } as React.CSSProperties}>
              <div className="info-banner" role="status">
                <span className="t-caption">
                  {t('main_settings_cloud_broker_waiting_hint')}{' '}
                  <a
                    href={pendingBroker.authUrl}
                    target="_blank"
                    rel="noopener noreferrer"
                    style={{ color: 'var(--brand-text)', textDecoration: 'underline' }}
                  >
                    {t('main_settings_cloud_oauth_reopen_link')}
                  </a>
                </span>
              </div>

              <div className="form-field">
                <label className="form-label" htmlFor="cloud-broker-handoff-input">
                  {t('main_settings_cloud_broker_handoff_label')}
                </label>
                <span id="cloud-broker-handoff-hint" className="form-hint">
                  {t('main_settings_cloud_broker_handoff_hint')}
                </span>
                <div
                  className="od-row"
                  style={{ '--od-gap': '10px', flexWrap: 'wrap' } as React.CSSProperties}
                >
                  <input
                    id="cloud-broker-handoff-input"
                    className="form-input t-mono od-fill"
                    style={{ minWidth: 'min(200px, 100%)' }}
                    type="text"
                    aria-describedby="cloud-broker-handoff-hint"
                    placeholder="rcb1...."
                    data-testid={RecompilerrTestTags.MAIN_SETTINGS_CLOUD_BROKER_HANDOFF_INPUT}
                    value={brokerHandoffInput}
                    onChange={(e) => setBrokerHandoffInput(e.target.value)}
                  />
                  <AppButton
                    variant="secondary"
                    loading={isPending('cloud-oauth-exchange')}
                    disabled={!brokerHandoffInput.trim()}
                    data-testid={RecompilerrTestTags.MAIN_SETTINGS_CLOUD_BROKER_EXCHANGE_BTN}
                    onClick={() => void handleCompleteBrokerHandoff()}
                  >
                    <span>{t('main_settings_cloud_code_submit_btn')}</span>
                  </AppButton>
                </div>
              </div>
            </div>
          ) : null}

          <details
            open={Boolean(returnedCode)}
            data-testid={RecompilerrTestTags.MAIN_SETTINGS_CLOUD_CUSTOM_TOGGLE}
            style={{
              borderTop: '1px solid var(--border-subtle)',
              paddingTop: '12px',
            }}
          >
            <summary
              className="t-body"
              style={{ cursor: 'pointer', fontWeight: 500, color: 'var(--text-secondary)' }}
            >
              {t('main_settings_cloud_custom_advanced_title')}
            </summary>
            <div className="od-stack" style={{ '--od-gap': '14px', marginTop: '14px' } as React.CSSProperties}>
              <span className="t-caption">{t('main_settings_cloud_oauth_desc')}</span>
              <CloudCustomOAuthSection
                cloud={cloud}
                initialCode={returnedCode}
                initialRedirectUri={initialRedirectUri}
                showConnectionActions={false}
                testLoading={testLoading}
                isPending={isPending}
                onStartOAuth={onStartOAuth}
                onExchangeOAuth={onExchangeOAuth}
                onTestConnection={onTestConnection}
                onDisconnect={onDisconnect}
                onConsumedReturnedCode={() => navigate(pathname, { replace: true })}
              />
            </div>
          </details>
        </>
      ) : (
        <CloudCustomOAuthSection
          cloud={cloud}
          initialCode={returnedCode}
          initialRedirectUri={initialRedirectUri}
          showConnectionActions
          testLoading={testLoading}
          isPending={isPending}
          onStartOAuth={onStartOAuth}
          onExchangeOAuth={onExchangeOAuth}
          onTestConnection={onTestConnection}
          onDisconnect={onDisconnect}
          onConsumedReturnedCode={() => navigate(pathname, { replace: true })}
        />
      )}

      {testResult ? (
        <div className={`info-banner ${testResult.ok ? '' : 'info-banner--error'}`} role="status">
          <div
            className="od-row"
            style={{ '--od-gap': '10px', flexWrap: 'wrap' } as React.CSSProperties}
          >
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
