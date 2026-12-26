import type { AiConfigMode } from '../../../../data/model/AiConfigMode';
import type { User } from '../../../../data/model/User';
import { useI18n } from '../../../../i18n/useI18n';
import { FormatHelper } from '../../../../util/FormatHelper';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppButton } from '../../../components/AppButton';
import type { UserAction } from '../UserAction';

export function UsersSettingsTab({
  currentUserId,
  users,
  aiConfigMode,
  userAction,
  onOpenNewUser,
  onToggleRole,
  onToggleActive,
  onDeleteUser,
}: {
  currentUserId: string;
  users: User[];
  aiConfigMode?: AiConfigMode;
  userAction: (userId: string) => UserAction | undefined;
  onOpenNewUser: () => void;
  onToggleRole: (user: User) => void;
  onToggleActive: (user: User) => void;
  onDeleteUser: (user: User) => void;
}) {
  const { t, lang } = useI18n();

  return (
    <section className="panel-card od-stack" style={{ '--od-gap': '18px' } as React.CSSProperties}>
      <div className="od-row" style={{ justifyContent: 'space-between', flexWrap: 'wrap' }}>
        <div className="od-field">
          <h2 className="t-h2">
            {t('main_settings_tab_users')}{' '}
            <span className="t-mono" style={{ color: 'var(--text-secondary)', fontSize: '1rem' }}>
              {`(${users.length})`}
            </span>
          </h2>
          <span className="t-caption">{t('main_settings_users_desc')}</span>
        </div>
        <AppButton
          variant="primary"
          icon="plus"
          iconSize="16px"
          data-testid={RecompilerrTestTags.MAIN_SETTINGS_USERS_NEW_BTN}
          onClick={onOpenNewUser}
        >
          <span>{t('main_settings_users_new_btn')}</span>
        </AppButton>
      </div>

      <div className="users-list" data-testid={RecompilerrTestTags.MAIN_SETTINGS_USERS_LIST}>
        {users.map((user) => {
          const isSelf = user.id === currentUserId;
          const running = userAction(user.id);
          const lastSeen = user.last_login_at
            ? FormatHelper.formatDateTime(user.last_login_at, lang)
            : t('main_settings_users_never');
          return (
            <div key={user.id} className="user-row">
              <div className="od-row" style={{ '--od-gap': '12px' } as React.CSSProperties}>
                <span className="avatar-circle">{user.initials}</span>
                <div className="od-field">
                  <div className="od-cluster" style={{ '--od-gap': '8px' } as React.CSSProperties}>
                    <span className="t-title">{user.display_name}</span>
                    <span
                      className="t-mono"
                      style={{ color: 'var(--text-muted)', fontSize: '0.75rem' }}
                    >
                      {`@${user.username}`}
                    </span>
                    <span className={`role-tag ${user.role === 'ADMIN' ? '' : 'role-tag--user'}`}>
                      {user.role === 'ADMIN' ? t('common_role_admin') : t('common_role_user')}
                    </span>
                    <span className="status-badge" data-tone={user.active ? 'ready' : 'idle'}>
                      {user.active ? t('common_active') : t('common_disabled')}
                    </span>
                    {aiConfigMode === 'per_user' ? (
                      <span
                        className="status-badge"
                        data-tone={user.ai_configured ? 'ready' : 'idle'}
                      >
                        {user.ai_configured
                          ? t('main_settings_users_ai_configured')
                          : t('main_settings_users_ai_not_configured')}
                      </span>
                    ) : null}
                  </div>
                  <span className="t-caption">{`${t('main_settings_users_last_seen')}: ${lastSeen}`}</span>
                </div>
              </div>

              <div className="od-cluster">
                <AppButton
                  variant="secondary"
                  size="sm"
                  icon="shield"
                  iconSize="13px"
                  loading={running === 'role'}
                  disabled={isSelf || running !== undefined}
                  data-testid={`${RecompilerrTestTags.MAIN_SETTINGS_USER_ROLE_PREFIX}${user.id}`}
                  onClick={() => onToggleRole(user)}
                >
                  <span>
                    {user.role === 'ADMIN'
                      ? t('main_settings_users_set_user')
                      : t('main_settings_users_make_admin')}
                  </span>
                </AppButton>
                <AppButton
                  variant="secondary"
                  size="sm"
                  loading={running === 'active'}
                  disabled={isSelf || running !== undefined}
                  data-testid={`${RecompilerrTestTags.MAIN_SETTINGS_USER_ACTIVE_PREFIX}${user.id}`}
                  onClick={() => onToggleActive(user)}
                >
                  <span>
                    {user.active
                      ? t('main_settings_users_disable')
                      : t('main_settings_users_enable')}
                  </span>
                </AppButton>
                <AppButton
                  variant="danger"
                  size="sm"
                  icon="trash"
                  iconSize="14px"
                  disabled={isSelf || running !== undefined}
                  aria-label={t('main_settings_users_delete_aria', { username: user.username })}
                  onClick={() => onDeleteUser(user)}
                />
              </div>
            </div>
          );
        })}
      </div>
    </section>
  );
}
