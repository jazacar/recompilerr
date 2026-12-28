import { useRef, useState } from 'react';
import type { ReactNode } from 'react';
import type { CloudConfig } from '../../../../data/model/CloudConfig';
import type { WebdavConnectRequest } from '../../../../data/model/WebdavConnectRequest';
import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppButton } from '../../../components/AppButton';
import { ConfirmDialog } from '../../../components/ConfirmDialog';
import type { SettingsTarget } from '../SettingsTarget';
import type { WebdavTestOutcome } from '../WebdavTestOutcome';
import { WebdavConnectionForm } from './WebdavConnectionForm';
import { WebdavConnectionSummary } from './WebdavConnectionSummary';
import { WebdavOutcomeNotice } from './WebdavOutcomeNotice';

export function WebdavConnectionCard({
  cloud,
  hasSavedPassword,
  activeProviderName,
  outcome,
  testLoading,
  isPending,
  onConnect,
  onCancelTest,
  onDismissOutcome,
  onTestConnection,
  onDisconnect,
  children,
}: {
  cloud: CloudConfig;
  /** Also while the server uses another provider. */
  hasSavedPassword: boolean;
  /** Of the provider whose games would be hidden, or null. */
  activeProviderName: string | null;
  outcome: WebdavTestOutcome | null;
  testLoading: boolean;
  isPending: (target: SettingsTarget) => boolean;
  onConnect: (req: WebdavConnectRequest) => Promise<boolean>;
  onCancelTest: () => void;
  onDismissOutcome: () => void;
  onTestConnection: () => void;
  onDisconnect: () => void;
  /** Settings of the connection in use. They are hidden while the form is open, which has them too. */
  children?: ReactNode;
}) {
  const { t } = useI18n();
  const saved = cloud.webdav ?? null;
  const isConnected = saved !== null && cloud.active_provider === 'webdav' && cloud.connected;
  const [isEditing, setIsEditing] = useState(false);
  const [confirmsDisconnect, setConfirmsDisconnect] = useState(false);
  // What a question is about. Its password only stays here until the connection works
  const requestRef = useRef<WebdavConnectRequest | null>(null);

  const isConnecting = isPending('webdav-connect');
  const showsForm = !isConnected || isEditing;

  const connect = async (req: WebdavConnectRequest) => {
    requestRef.current = req;
    const isDone = await onConnect(req);
    if (!isDone) return;
    requestRef.current = null;
    setIsEditing(false);
  };

  const handleAnswer = (
    answer: Pick<WebdavConnectRequest, 'create_root_folder' | 'missing_id_action'>,
  ) => {
    // A test of the saved connection has no request
    const request = requestRef.current ?? (saved && savedRequest(saved));
    if (request) void connect({ ...request, ...answer });
  };

  const forgetTest = () => {
    requestRef.current = null;
    onDismissOutcome();
  };

  return (
    <>
      <section
        className="panel-card od-stack"
        style={{ '--od-gap': '16px' } as React.CSSProperties}
        data-testid={RecompilerrTestTags.MAIN_SETTINGS_WEBDAV_CARD}
      >
        <div className="od-field">
          <div
            className="od-row"
            style={{ justifyContent: 'space-between', flexWrap: 'wrap', '--od-gap': '8px' } as React.CSSProperties}
          >
            <h2 className="t-h2">{t('main_settings_webdav_title')}</h2>
            {isConnected ? (
              <span className="status-badge" data-tone="ready">
                {t('common_connected')}
              </span>
            ) : null}
          </div>
          {showsForm ? (
            <span className="t-caption">
              {t(isConnected ? 'main_settings_webdav_change_hint' : 'main_settings_webdav_intro')}
            </span>
          ) : null}
        </div>

        {isConnected && !isEditing ? (
          <>
            <WebdavConnectionSummary webdav={saved} />
            <div className="od-cluster" style={{ '--od-gap': '10px' } as React.CSSProperties}>
              <AppButton
                variant="secondary"
                icon="sparkles"
                iconSize="14px"
                loading={testLoading || isConnecting}
                data-testid={RecompilerrTestTags.MAIN_SETTINGS_WEBDAV_TEST_BTN}
                onClick={() => {
                  forgetTest();
                  onTestConnection();
                }}
              >
                <span>{t('main_settings_cloud_test_btn')}</span>
              </AppButton>
              <AppButton
                variant="secondary"
                icon="edit"
                iconSize="14px"
                disabled={testLoading || isConnecting}
                data-testid={RecompilerrTestTags.MAIN_SETTINGS_WEBDAV_CHANGE_BTN}
                onClick={() => {
                  forgetTest();
                  setIsEditing(true);
                }}
              >
                <span>{t('main_settings_webdav_change_btn')}</span>
              </AppButton>
              <AppButton
                variant="danger"
                size="sm"
                loading={isPending('cloud-disconnect')}
                disabled={isConnecting}
                data-testid={RecompilerrTestTags.MAIN_SETTINGS_CLOUD_DISCONNECT_BTN}
                onClick={() => setConfirmsDisconnect(true)}
              >
                <span>{t('main_settings_cloud_disconnect_btn')}</span>
              </AppButton>
            </div>
            {testLoading || isConnecting ? (
              <div className="od-cluster" style={{ '--od-gap': '10px' } as React.CSSProperties}>
                <p className="t-caption od-fill" role="status">
                  {t('main_settings_webdav_testing')}
                </p>
                <AppButton
                  variant="ghost"
                  size="sm"
                  data-testid={RecompilerrTestTags.MAIN_SETTINGS_WEBDAV_CANCEL_BTN}
                  onClick={onCancelTest}
                >
                  <span>{t('common_cancel')}</span>
                </AppButton>
              </div>
            ) : null}
          </>
        ) : null}

        {!isConnected && activeProviderName ? (
          <div className="info-banner info-banner--info">
            <span className="t-caption" style={{ color: 'var(--text-primary)' }}>
              {t('main_settings_webdav_replaces_active', { provider: activeProviderName })}
            </span>
          </div>
        ) : null}

        {showsForm ? (
          <WebdavConnectionForm
            saved={saved}
            hasSavedPassword={hasSavedPassword}
            zipPasswordSet={cloud.zip_password_set}
            isConnecting={isConnecting}
            outcome={outcome}
            onSubmit={(req) => void connect(req)}
            onCancelTest={onCancelTest}
            onClose={
              isConnected
                ? () => {
                    forgetTest();
                    setIsEditing(false);
                  }
                : undefined
            }
            onEdit={forgetTest}
          />
        ) : null}

        {outcome && !isConnecting && !testLoading ? (
          <WebdavOutcomeNotice outcome={outcome} onAnswer={handleAnswer} />
        ) : null}

        <ConfirmDialog
          open={confirmsDisconnect}
          title={t('main_settings_webdav_disconnect_title')}
          message={t('main_settings_webdav_disconnect_desc')}
          confirmLabel={t('main_settings_cloud_disconnect_btn')}
          onCancel={() => setConfirmsDisconnect(false)}
          onConfirm={() => {
            setConfirmsDisconnect(false);
            onDisconnect();
          }}
        />
      </section>
      {isConnected && !isEditing ? children : null}
    </>
  );
}

function savedRequest(saved: NonNullable<CloudConfig['webdav']>): WebdavConnectRequest {
  const { url, username, root_folder, encrypt_files } = saved;
  return { url, username, root_folder, encrypt_files };
}
