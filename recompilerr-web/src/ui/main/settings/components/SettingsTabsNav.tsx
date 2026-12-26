import type { SettingsTabId } from '../../../../data/model/SettingsTabId';
import { useI18n } from '../../../../i18n/useI18n';
import { RecompilerrTestTags } from '../../../../util/RecompilerrTestTags';
import { AppIcon } from '../../../components/AppIcon';
import type { IconName } from '../../../components/IconName';

const ALL_TABS: { id: SettingsTabId; labelKey: string; icon: IconName; adminOnly: boolean }[] = [
  { id: 'account', labelKey: 'main_settings_tab_account', icon: 'user', adminOnly: false },
  { id: 'ai', labelKey: 'main_settings_tab_ai', icon: 'opencode', adminOnly: false },
  { id: 'api', labelKey: 'main_settings_tab_api', icon: 'key', adminOnly: true },
  { id: 'storage', labelKey: 'main_settings_tab_storage', icon: 'hardDrive', adminOnly: true },
  { id: 'perf', labelKey: 'main_settings_tab_perf', icon: 'sliders', adminOnly: true },
  { id: 'consoles', labelKey: 'main_settings_tab_consoles', icon: 'gamepad', adminOnly: true },
  { id: 'users', labelKey: 'main_settings_tab_users', icon: 'users', adminOnly: true },
];

export function SettingsTabsNav({
  activeTab,
  isAdmin,
  onSelectTab,
}: {
  activeTab: SettingsTabId;
  isAdmin: boolean;
  onSelectTab: (tab: SettingsTabId) => void;
}) {
  const { t } = useI18n();
  const visibleTabs = ALL_TABS.filter((tab) => !tab.adminOnly || isAdmin);

  return (
    <nav
      className="settings-tabs"
      role="tablist"
      aria-label={t('main_settings_title')}
      data-testid={RecompilerrTestTags.MAIN_SETTINGS_TABS}
    >
      {visibleTabs.map((tab) => (
        <button
          key={tab.id}
          type="button"
          className="settings-tab-btn"
          role="tab"
          aria-selected={activeTab === tab.id}
          data-testid={`${RecompilerrTestTags.MAIN_SETTINGS_TAB_PREFIX}${tab.id}`}
          onClick={() => onSelectTab(tab.id)}
        >
          <AppIcon name={tab.icon} size="17px" />
          <span>{t(tab.labelKey)}</span>
        </button>
      ))}
    </nav>
  );
}
