import { useState } from 'react';
import type { ApiToken } from '../../../../data/model/ApiToken';
import { useI18n } from '../../../../i18n/useI18n';
import { FormatHelper } from '../../../../util/FormatHelper';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppButton } from '../../../components/AppButton';
import { AppIcon } from '../../../components/AppIcon';
import { ConfirmDialog } from '../../../components/ConfirmDialog';

export function ApiTokensCard({
  tokens,
  isRevokingToken,
  onOpenCreateModal,
  onRevokeToken,
}: {
  tokens: ApiToken[];
  isRevokingToken: (id: string) => boolean;
  onOpenCreateModal: () => void;
  onRevokeToken: (token: ApiToken) => Promise<void>;
}) {
  const { t, lang } = useI18n();
  const [pendingRevoke, setPendingRevoke] = useState<ApiToken | null>(null);

  return (
    <section
      className="panel-card od-stack"
      style={{ '--od-gap': '14px' } as React.CSSProperties}
      data-testid={RecompilerrTestTags.MAIN_SETTINGS_API_TOKENS_CARD}
    >
      <div className="od-row" style={{ justifyContent: 'space-between', flexWrap: 'wrap', gap: '12px' }}>
        <div className="od-row" style={{ '--od-gap': '10px' } as React.CSSProperties}>
          <AppIcon name="key" size="20px" />
          <div className="od-field">
            <h2 className="t-h2">{t('main_settings_api_tokens_title')}</h2>
            <p className="t-caption">{t('main_settings_api_tokens_desc')}</p>
          </div>
        </div>
        <AppButton
          variant="primary"
          size="sm"
          icon="plus"
          iconSize="15px"
          data-testid={RecompilerrTestTags.MAIN_SETTINGS_API_TOKEN_NEW_BTN}
          onClick={onOpenCreateModal}
        >
          <span>{t('main_settings_api_tokens_new')}</span>
        </AppButton>
      </div>

      {tokens.length === 0 ? (
        <p className="t-caption" style={{ color: 'var(--text-secondary)' }}>
          {t('main_settings_api_tokens_empty')}
        </p>
      ) : (
        <div className="od-stack" style={{ '--od-gap': '10px' } as React.CSSProperties}>
          {tokens.map((tok) => (
            <div
              key={tok.id}
              className="panel-card panel-card--compact"
              style={{ background: 'var(--bg-elevated)' }}
              data-testid={`${RecompilerrTestTags.MAIN_SETTINGS_API_TOKEN_ROW_PREFIX}${tok.id}`}
            >
              <div
                className="od-row"
                style={{ justifyContent: 'space-between', flexWrap: 'wrap', gap: '12px' }}
              >
                <div className="od-field od-fill">
                  <div className="od-cluster" style={{ '--od-gap': '8px' } as React.CSSProperties}>
                    <span className="t-title">{tok.name}</span>
                    <code className="t-mono" style={{ fontSize: '0.75rem', color: 'var(--text-secondary)' }}>
                      {tok.token_prefix}
                    </code>
                  </div>
                  <span className="t-caption">
                    {t('main_settings_api_token_meta', {
                      owner: tok.owner_username || tok.user_id,
                      created: FormatHelper.formatDateTime(tok.created_at, lang),
                      lastUsed: tok.last_used_at
                        ? FormatHelper.formatDateTime(tok.last_used_at, lang)
                        : t('main_settings_api_token_never_used'),
                      expires: tok.expires_at
                        ? FormatHelper.formatDateTime(tok.expires_at, lang)
                        : t('main_settings_api_token_never_expires'),
                    })}
                  </span>
                </div>
                <AppButton
                  variant="danger"
                  size="sm"
                  icon="trash"
                  iconSize="14px"
                  loading={isRevokingToken(tok.id)}
                  data-testid={`${RecompilerrTestTags.MAIN_SETTINGS_API_TOKEN_REVOKE_PREFIX}${tok.id}`}
                  onClick={() => setPendingRevoke(tok)}
                >
                  <span>{t('main_settings_api_token_revoke')}</span>
                </AppButton>
              </div>
            </div>
          ))}
        </div>
      )}

      <ConfirmDialog
        open={pendingRevoke !== null}
        title={t('main_settings_api_token_revoke_title')}
        message={t('main_settings_api_token_revoke_message', {
          name: pendingRevoke?.name ?? '',
        })}
        confirmLabel={t('main_settings_api_token_revoke')}
        loading={pendingRevoke ? isRevokingToken(pendingRevoke.id) : false}
        onCancel={() => setPendingRevoke(null)}
        onConfirm={() => {
          if (!pendingRevoke) return;
          const target = pendingRevoke;
          void onRevokeToken(target).then(() => setPendingRevoke(null));
        }}
      />
    </section>
  );
}
