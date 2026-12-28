import type { User } from '../../../../data/model/User';
import { useI18n } from '../../../../i18n/useI18n';
import { AppButton } from '../../../components/AppButton';
import { BrandLogo } from '../../../components/BrandLogo';
import { LanguageSelector } from '../../../components/LanguageSelector';

export function MobileTopbar({
  user,
  isAdmin,
  onNavigateLibrary,
  onNavigateAccount,
  onOpenUpload,
}: {
  user: User;
  isAdmin: boolean;
  onNavigateLibrary: () => void;
  onNavigateAccount: () => void;
  onOpenUpload: () => void;
}) {
  const { t } = useI18n();

  return (
    <div className="mobile-topbar">
      <button
        type="button"
        className="app-btn app-btn--ghost"
        style={{ padding: 0 }}
        aria-label={t('common_app_name')}
        onClick={onNavigateLibrary}
      >
        <BrandLogo height={28} />
      </button>
      <div className="od-row" style={{ '--od-gap': '8px' } as React.CSSProperties}>
        <LanguageSelector />
        {isAdmin ? (
          <AppButton variant="primary" size="sm" icon="plus" iconSize="15px" onClick={onOpenUpload}>
            <span>{t('main_library_add_game')}</span>
          </AppButton>
        ) : null}
        <button
          type="button"
          className="avatar-circle"
          style={{ cursor: 'pointer' }}
          aria-label={user.display_name}
          onClick={onNavigateAccount}
        >
          {user.initials}
        </button>
      </div>
    </div>
  );
}
