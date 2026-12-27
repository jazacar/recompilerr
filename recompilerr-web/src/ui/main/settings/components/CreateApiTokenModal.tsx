import { useState } from 'react';
import type { CreateApiTokenRequest } from '../../../../data/model/CreateApiTokenRequest';
import type { CreateApiTokenResponse } from '../../../../data/model/CreateApiTokenResponse';
import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { copyToClipboard } from '../../../../util/copyToClipboard';
import { AppButton } from '../../../components/AppButton';
import { AppDialog } from '../../../components/AppDialog';
import { AppIcon } from '../../../components/AppIcon';
import { useToast } from '../../../components/useToast';

export function CreateApiTokenModal({
  open,
  isCreating,
  createdToken,
  onClose,
  onCreate,
}: {
  open: boolean;
  isCreating: boolean;
  createdToken: CreateApiTokenResponse | null;
  onClose: () => void;
  onCreate: (req: CreateApiTokenRequest) => Promise<void>;
}) {
  const { t } = useI18n();
  const { showToast } = useToast();
  const [name, setName] = useState('');
  const [expiration, setExpiration] = useState<'never' | '30' | '90' | '365'>('never');

  const handleClose = () => {
    setName('');
    setExpiration('never');
    onClose();
  };

  const handleCopy = async () => {
    if (!createdToken) return;
    const copied = await copyToClipboard(createdToken.token);
    if (copied) {
      showToast(t('main_settings_api_token_copied'), 'success');
    } else {
      showToast(t('main_settings_api_token_copy_failed'), 'warning');
    }
  };

  const handleSubmit = (ev: React.FormEvent) => {
    ev.preventDefault();
    const trimmed = name.trim();
    if (!trimmed) return;
    const req: CreateApiTokenRequest = { name: trimmed };
    if (expiration !== 'never') {
      req.expires_in_days = Number(expiration);
    }
    void onCreate(req);
  };

  if (createdToken) {
    return (
      <AppDialog
        open={open}
        title={t('main_settings_api_token_created_title')}
        closedby="any"
        onClose={handleClose}
        testId={RecompilerrTestTags.MODAL_API_TOKEN_DIALOG}
        footer={
          <AppButton variant="primary" autoFocus onClick={handleClose}>
            <span>{t('common_close')}</span>
          </AppButton>
        }
      >
        <div className="info-banner info-banner--warning" role="status">
          <div className="od-row" style={{ '--od-gap': '10px' } as React.CSSProperties}>
            <AppIcon name="alertTriangle" size="18px" />
            <span className="t-caption">{t('main_settings_api_token_reveal_once')}</span>
          </div>
        </div>

        <div className="form-field">
          <label className="form-label" htmlFor="created-api-token-value">
            {createdToken.api_token.name}
          </label>
          <div className="od-row" style={{ '--od-gap': '8px' } as React.CSSProperties}>
            <input
              id="created-api-token-value"
              className="form-input t-mono od-fill"
              type="text"
              readOnly
              value={createdToken.token}
              data-testid={RecompilerrTestTags.MODAL_API_TOKEN_REVEAL_INPUT}
            />
            <AppButton
              variant="secondary"
              icon="copy"
              iconSize="15px"
              data-testid={RecompilerrTestTags.MODAL_API_TOKEN_COPY_BTN}
              onClick={() => void handleCopy()}
            >
              <span>{t('main_settings_api_copy')}</span>
            </AppButton>
          </div>
        </div>
      </AppDialog>
    );
  }

  return (
    <AppDialog
      open={open}
      title={t('main_settings_api_token_modal_title')}
      closedby="any"
      onClose={handleClose}
      testId={RecompilerrTestTags.MODAL_API_TOKEN_DIALOG}
      footer={
        <>
          <AppButton variant="ghost" onClick={handleClose} disabled={isCreating}>
            <span>{t('common_cancel')}</span>
          </AppButton>
          <AppButton
            variant="primary"
            type="submit"
            form="create-api-token-form"
            loading={isCreating}
            disabled={!name.trim()}
            data-testid={RecompilerrTestTags.MODAL_API_TOKEN_SUBMIT}
          >
            <span>{t('main_settings_api_token_modal_submit')}</span>
          </AppButton>
        </>
      }
    >
      <form
        id="create-api-token-form"
        className="od-stack"
        style={{ '--od-gap': '14px' } as React.CSSProperties}
        onSubmit={handleSubmit}
      >
        <div className="form-field">
          <label className="form-label" htmlFor="api-token-name-input">
            {t('main_settings_api_token_name_label')}
          </label>
          <input
            id="api-token-name-input"
            className="form-input"
            type="text"
            required
            maxLength={100}
            placeholder={t('main_settings_api_token_name_placeholder')}
            value={name}
            data-testid={RecompilerrTestTags.MODAL_API_TOKEN_NAME}
            onChange={(ev) => setName(ev.target.value)}
          />
        </div>

        <div className="form-field">
          <label className="form-label" htmlFor="api-token-expiry-select">
            {t('main_settings_api_token_expiry_label')}
          </label>
          <select
            id="api-token-expiry-select"
            className="form-select"
            value={expiration}
            data-testid={RecompilerrTestTags.MODAL_API_TOKEN_EXPIRY}
            onChange={(ev) =>
              setExpiration(ev.target.value as 'never' | '30' | '90' | '365')
            }
          >
            <option value="never">{t('main_settings_api_token_expiry_never')}</option>
            <option value="30">{t('main_settings_api_token_expiry_30d')}</option>
            <option value="90">{t('main_settings_api_token_expiry_90d')}</option>
            <option value="365">{t('main_settings_api_token_expiry_1y')}</option>
          </select>
        </div>
      </form>
    </AppDialog>
  );
}
