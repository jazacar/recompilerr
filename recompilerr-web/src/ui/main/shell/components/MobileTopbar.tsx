import type { User } from '../../../../data/model/User';
import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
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
    <div className="mobile-topbar" data-testid={RecompilerrTestTags.MAIN_SHELL_MOBILE_TOPBAR}>
      <button
        type="button"
        className="app-btn app-btn--ghost"
        style={{ padding: 0 }}
        aria-label={t('common_app_name')}
        onClick={onNavigateLibrary}
      >
        <BrandLogo height={28} />
      </button>
      <div className="mobile-topbar__actions">
        <LanguageSelector />
        {isAdmin ? (
          <AppButton
            variant="primary"
            size="sm"
            icon="plus"
            iconSize="18px"
            // Its text is hidden on a phone
            aria-label={t('main_library_add_game')}
            onClick={onOpenUpload}
          >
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
