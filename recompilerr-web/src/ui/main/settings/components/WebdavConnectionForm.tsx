import { useEffect, useRef, useState } from 'react';
import type { ChangeEvent, FormEvent } from 'react';
import type { WebdavConfig } from '../../../../data/model/WebdavConfig';
import type { WebdavConnectRequest } from '../../../../data/model/WebdavConnectRequest';
import { useI18n } from '../../../../i18n/useI18n';
import { FormValidationHelper } from '../../../../util/FormValidationHelper';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppButton } from '../../../components/AppButton';
import { FormErrorMessage } from '../../../components/FormErrorMessage';
import type { WebdavTestOutcome } from '../WebdavTestOutcome';

const DEFAULT_FOLDER = 'Recompilerr';
const PEM_START = '-----BEGIN CERTIFICATE-----';
const URL_ERRORS = [
  'cloud_url_invalid',
  'cloud_url_not_webdav',
  'cloud_url_incomplete',
  'cloud_redirect_refused',
];
const PASSWORD_ERRORS = ['cloud_credentials_rejected', 'cloud_password_required'];

function originOf(url: string): string | null {
  try {
    return new URL(url.trim()).origin;
  } catch {
    return null;
  }
}

export function WebdavConnectionForm({
  saved,
  hasSavedPassword,
  zipPasswordSet,
  isConnecting,
  outcome,
  onSubmit,
  onCancelTest,
  onClose,
  onEdit,
}: {
  saved: WebdavConfig | null;
  hasSavedPassword: boolean;
  zipPasswordSet: boolean;
  isConnecting: boolean;
  outcome: WebdavTestOutcome | null;
  onSubmit: (req: WebdavConnectRequest) => void;
  onCancelTest: () => void;
  /** Without it there is no connection to go back to. */
  onClose?: () => void;
  onEdit: () => void;
}) {
  const { t } = useI18n();
  const [url, setUrl] = useState(saved?.url ?? '');
  const [username, setUsername] = useState(saved?.username ?? '');
  const [password, setPassword] = useState('');
  const [folder, setFolder] = useState((saved?.root_folder ?? DEFAULT_FOLDER).replace(/^\/+/, ''));
  const [certificate, setCertificate] = useState(saved?.ca_certificate ?? '');
  const [encryptFiles, setEncryptFiles] = useState(saved?.encrypt_files ?? false);

  const urlRef = useRef<HTMLInputElement | null>(null);
  const passwordRef = useRef<HTMLInputElement | null>(null);
  const certificateRef = useRef<HTMLTextAreaElement | null>(null);
  const certificateDetailsRef = useRef<HTMLDetailsElement | null>(null);
  const certificateFileRef = useRef<HTMLInputElement | null>(null);
  const submitRef = useRef<HTMLDivElement | null>(null);

  // The server has the last word: it only uses the saved password where it was typed for
  const isSameAccount =
    saved !== null &&
    originOf(url) === originOf(saved.url) &&
    username.trim() === saved.username;
  const keepsPassword = hasSavedPassword && isSameAccount;
  const passwordHint = keepsPassword
    ? t('main_settings_webdav_password_keep_hint')
    : hasSavedPassword && originOf(url)
      ? t('main_settings_webdav_password_again_hint')
      : t('main_settings_webdav_password_hint');

  useEffect(() => {
    const isValid = !certificate.trim() || certificate.includes(PEM_START);
    certificateRef.current?.setCustomValidity(isValid ? '' : t('main_settings_webdav_ca_error'));
  }, [certificate, t]);

  // The fields were disabled during the test, so the focus is lost. The questions take it themselves
  const failedCode = outcome && !outcome.ok ? (outcome.code ?? 'unknown') : null;
  useEffect(() => {
    if (!failedCode || isConnecting) return;
    if (URL_ERRORS.includes(failedCode)) urlRef.current?.focus();
    else if (PASSWORD_ERRORS.includes(failedCode)) passwordRef.current?.focus();
    else if (!['cloud_root_folder_missing', 'cloud_storage_id_missing'].includes(failedCode)) {
      submitRef.current?.querySelector('button')?.focus();
    }
  }, [failedCode, isConnecting]);

  /** What the last test said is not about the new values. */
  const edit =
    <E extends HTMLInputElement | HTMLTextAreaElement>(set: (value: string) => void) =>
    (ev: ChangeEvent<E>) => {
      set(ev.target.value);
      onEdit();
    };

  const handleCertificateFile = async (ev: ChangeEvent<HTMLInputElement>) => {
    const file = ev.target.files?.[0];
    ev.target.value = '';
    if (!file) return;
    setCertificate((await file.text()).trim());
    onEdit();
  };

  const handleSubmit = (ev: FormEvent<HTMLFormElement>) => {
    ev.preventDefault();
    if (certificateRef.current?.validity.valid === false && certificateDetailsRef.current) {
      certificateDetailsRef.current.open = true;
    }
    if (!FormValidationHelper.markFormFieldsInvalid(ev.currentTarget)) return;
    onSubmit({
      url: url.trim(),
      username: username.trim(),
      ...(password ? { password } : {}),
      root_folder: folder.trim(),
      ca_certificate: certificate.trim(),
      encrypt_files: encryptFiles,
    });
  };

  return (
    <form
      className="od-stack"
      style={{ '--od-gap': '16px' } as React.CSSProperties}
      onSubmit={handleSubmit}
      autoComplete="off"
      noValidate
      data-testid={RecompilerrTestTags.MAIN_SETTINGS_WEBDAV_FORM}
    >
      <fieldset className="webdav-fields" disabled={isConnecting}>
        <div className="form-field">
          <label className="form-label" htmlFor="webdav-url">
            {t('main_settings_webdav_url_label')}
          </label>
          <span id="webdav-url-hint" className="form-hint">
            {t('main_settings_webdav_url_hint')}
          </span>
          <input
            ref={urlRef}
            id="webdav-url"
            className="form-input t-mono"
            type="url"
            inputMode="url"
            required
            pattern="[Hh][Tt][Tt][Pp][Ss]?://.+"
            spellCheck={false}
            autoCapitalize="none"
            placeholder="https://cloud.example.com/remote.php/dav/files/user/"
            aria-describedby="webdav-url-hint"
            data-error="webdav-url-error"
            data-testid={RecompilerrTestTags.MAIN_SETTINGS_WEBDAV_URL}
            value={url}
            onChange={edit(setUrl)}
          />
          <FormErrorMessage id="webdav-url-error" message={t('main_settings_webdav_url_error')} />
        </div>

        {/^\s*http:\/\//i.test(url) ? (
          <div
            className="info-banner"
            role="status"
            data-testid={RecompilerrTestTags.MAIN_SETTINGS_WEBDAV_HTTP_WARNING}
          >
            <span className="t-caption" style={{ color: 'var(--text-primary)' }}>
              {t('main_settings_webdav_http_warning')}
            </span>
          </div>
        ) : null}

        <div className="webdav-field-pair">
          <div className="form-field">
            <label className="form-label" htmlFor="webdav-username">
              {t('main_settings_webdav_username_label')}
            </label>
            <input
              id="webdav-username"
              className="form-input"
              type="text"
              required
              pattern=".*\S.*"
              autoComplete="off"
              spellCheck={false}
              autoCapitalize="none"
              data-error="webdav-username-error"
              data-testid={RecompilerrTestTags.MAIN_SETTINGS_WEBDAV_USERNAME}
              value={username}
              onChange={edit(setUsername)}
            />
            <FormErrorMessage
              id="webdav-username-error"
              message={t('main_settings_webdav_username_error')}
            />
          </div>

          <div className="form-field">
            <label className="form-label" htmlFor="webdav-password">
              {t('main_settings_webdav_password_label')}
            </label>
            <input
              ref={passwordRef}
              id="webdav-password"
              className="form-input"
              type="password"
              required={!keepsPassword}
              autoComplete="new-password"
              placeholder={keepsPassword ? '••••••••' : undefined}
              aria-describedby="webdav-password-hint"
              data-error="webdav-password-error"
              data-testid={RecompilerrTestTags.MAIN_SETTINGS_WEBDAV_PASSWORD}
              value={password}
              onChange={edit(setPassword)}
            />
            <FormErrorMessage
              id="webdav-password-error"
              message={t('main_settings_webdav_password_error')}
            />
            <span id="webdav-password-hint" className="form-hint">
              {passwordHint}
            </span>
          </div>
        </div>

        <div className="form-field">
          <label className="form-label" htmlFor="webdav-folder">
            {t('main_settings_webdav_folder_label')}
          </label>
          <span id="webdav-folder-hint" className="form-hint">
            {t('main_settings_webdav_folder_hint')}
          </span>
          <input
            id="webdav-folder"
            className="form-input"
            type="text"
            required
            pattern=".*[^\s\/].*"
            autoComplete="off"
            spellCheck={false}
            aria-describedby="webdav-folder-hint"
            data-error="webdav-folder-error"
            data-testid={RecompilerrTestTags.MAIN_SETTINGS_WEBDAV_FOLDER}
            value={folder}
            onChange={edit(setFolder)}
          />
          <FormErrorMessage id="webdav-folder-error" message={t('main_settings_webdav_folder_error')} />
        </div>

        <div className="od-field" style={{ '--od-gap': '8px' } as React.CSSProperties}>
          <label className="rec-switch">
            <input
              type="checkbox"
              role="switch"
              checked={encryptFiles}
              data-testid={RecompilerrTestTags.MAIN_SETTINGS_WEBDAV_FORM_ENCRYPT}
              onChange={(e) => {
                setEncryptFiles(e.target.checked);
                onEdit();
              }}
            />
            <span className="t-body">{t('main_settings_webdav_encrypt_label')}</span>
          </label>
          {encryptFiles && zipPasswordSet ? null : (
            <div className={`info-banner ${encryptFiles ? 'info-banner--info' : ''}`}>
              <span className="t-caption" style={{ color: 'var(--text-primary)' }}>
                {t(
                  encryptFiles
                    ? 'main_settings_webdav_encrypt_next_step'
                    : 'main_settings_webdav_plain_warning',
                )}
              </span>
            </div>
          )}
        </div>

        <details
          ref={certificateDetailsRef}
          className="webdav-certificate"
          open={Boolean(saved?.ca_certificate)}
          data-testid={RecompilerrTestTags.MAIN_SETTINGS_WEBDAV_CA_TOGGLE}
        >
          <summary className="t-body">{t('main_settings_webdav_ca_title')}</summary>
          <div className="form-field">
            <label className="form-label" htmlFor="webdav-certificate">
              {t('main_settings_webdav_ca_label')}
            </label>
            <span id="webdav-certificate-hint" className="form-hint">
              {t('main_settings_webdav_ca_hint')}
            </span>
            <textarea
              ref={certificateRef}
              id="webdav-certificate"
              className="form-input form-textarea t-mono"
              rows={5}
              spellCheck={false}
              placeholder={PEM_START}
              aria-describedby="webdav-certificate-hint"
              data-error="webdav-certificate-error"
              data-testid={RecompilerrTestTags.MAIN_SETTINGS_WEBDAV_CA_INPUT}
              value={certificate}
              onChange={edit(setCertificate)}
            />
            <FormErrorMessage
              id="webdav-certificate-error"
              message={t('main_settings_webdav_ca_error')}
            />
            <div className="od-cluster">
              <input
                ref={certificateFileRef}
                type="file"
                accept=".pem,.crt,.cer"
                hidden
                data-testid={RecompilerrTestTags.MAIN_SETTINGS_WEBDAV_CA_FILE}
                onChange={(e) => void handleCertificateFile(e)}
              />
              <AppButton
                variant="secondary"
                size="sm"
                icon="folder"
                onClick={() => certificateFileRef.current?.click()}
              >
                <span>{t('main_settings_webdav_ca_file_btn')}</span>
              </AppButton>
              {certificate ? (
                <AppButton
                  variant="ghost"
                  size="sm"
                  onClick={() => {
                    setCertificate('');
                    onEdit();
                  }}
                >
                  <span>{t('common_clear')}</span>
                </AppButton>
              ) : null}
            </div>
          </div>
        </details>
      </fieldset>

      {isConnecting ? (
        <p className="t-caption" role="status">
          {t('main_settings_webdav_testing')}
        </p>
      ) : null}

      <div ref={submitRef} className="od-cluster" style={{ '--od-gap': '10px' } as React.CSSProperties}>
        <AppButton
          type="submit"
          variant="primary"
          icon="cloud"
          iconSize="15px"
          loading={isConnecting}
          data-testid={RecompilerrTestTags.MAIN_SETTINGS_WEBDAV_CONNECT_BTN}
        >
          <span>{t('main_settings_webdav_connect_btn')}</span>
        </AppButton>
        {isConnecting || onClose ? (
          <AppButton
            variant="ghost"
            data-testid={RecompilerrTestTags.MAIN_SETTINGS_WEBDAV_CANCEL_BTN}
            onClick={isConnecting ? onCancelTest : onClose}
          >
            <span>{t('common_cancel')}</span>
          </AppButton>
        ) : null}
      </div>
    </form>
  );
}
