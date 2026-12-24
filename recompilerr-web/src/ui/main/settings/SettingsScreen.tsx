import { useNavigate, useParams } from 'react-router-dom';
import type { SettingsTabId } from '../../../data/model/SettingsTabId';
import { useI18n } from '../../../i18n/useI18n';
import { AppLogger } from '../../../util/AppLogger';
import { RecompilerrTestTags } from '../../../util/RecompilerrTestTags';
import { useSession } from '../../app/useSession';
import { AuthRoute } from '../../auth/route/AuthRoute';
import { ConfirmDialog } from '../../components/ConfirmDialog';
import { MainRoute } from '../route/MainRoute';
import { AccountSettingsTab } from './components/AccountSettingsTab';
import { AiSettingsTab } from './components/AiSettingsTab';
import { ConsolesSettingsTab } from './components/ConsolesSettingsTab';
import { NewUserModal } from './components/NewUserModal';
import { PerformanceSettingsTab } from './components/PerformanceSettingsTab';
import { SettingsTabsNav } from './components/SettingsTabsNav';
import { StorageSettingsTab } from './components/StorageSettingsTab';
import { UsersSettingsTab } from './components/UsersSettingsTab';
import { useSettingsViewModel } from './useSettingsViewModel';

const TAG = 'SettingsScreen';
const VALID_TABS: SettingsTabId[] = ['account', 'ai', 'storage', 'perf', 'consoles', 'users'];

export function SettingsScreen() {
  const { tab } = useParams<{ tab?: string }>();
  const navigate = useNavigate();
  const { state: sessionState, isAdmin, logout } = useSession();
  const { t } = useI18n();

  const requestedTab: SettingsTabId = VALID_TABS.includes(tab as SettingsTabId)
    ? (tab as SettingsTabId)
    : 'account';
  const activeTab: SettingsTabId = isAdmin ? requestedTab : 'account';

  AppLogger.trace(TAG, `SettingsScreen - rendering tab=${activeTab}`);
  const vm = useSettingsViewModel(isAdmin);

  const user = sessionState.currentUser;
  if (!user) return null;

  const handleSelectTab = (nextTab: SettingsTabId) => {
    navigate(MainRoute.settingsTabPath(nextTab));
  };

  const handleLogout = () => {
    logout();
    navigate(AuthRoute.Login, { replace: true });
  };

  return (
    <div data-testid={RecompilerrTestTags.MAIN_SETTINGS_SCREEN}>
      <header
        className="od-stack"
        style={{ '--od-gap': '6px', marginBottom: '24px' } as React.CSSProperties}
      >
        <h1 className="t-h1">{t('main_settings_title')}</h1>
        <p className="t-caption">
          {isAdmin ? t('main_settings_subtitle_admin') : t('main_settings_subtitle_user')}
        </p>
      </header>

      <div className="settings-layout">
        <SettingsTabsNav
          activeTab={activeTab}
          isAdmin={isAdmin}
          onSelectTab={handleSelectTab}
        />

        <div className="settings-panel">
          {activeTab === 'account' ? (
            <AccountSettingsTab
              user={user}
              isAdmin={isAdmin}
              isChangingPassword={vm.state.isChangingPassword}
              onChangePassword={vm.changePassword}
              onLogout={handleLogout}
            />
          ) : vm.state.isLoading || !vm.state.settings ? (
            <div className="panel-card" aria-busy="true">
              <p className="t-caption">{t('common_loading')}</p>
            </div>
          ) : activeTab === 'ai' ? (
            <AiSettingsTab
              settings={vm.state.settings}
              opencodeModels={vm.state.opencodeModels}
              opencodeModelsSource={vm.state.opencodeModelsSource}
              opencodeModelsLoading={vm.state.opencodeModelsLoading}
              opencodeUsage={vm.state.opencodeUsage}
              opencodeUsageLoading={vm.state.opencodeUsageLoading}
              aiTestLoading={vm.state.aiTestLoading}
              aiTestResult={vm.state.aiTestResult}
              onSaveOpenCodeToken={(token) =>
                void vm.saveSettingsPatch({ opencode_token: token }, 'main_settings_ai_toast_saved')
              }
              onSelectOpenCodeModel={(model) =>
                void vm.saveSettingsPatch(
                  { opencode_model: model },
                  'main_settings_ai_model_toast_saved',
                )
              }
              onRefreshModels={() => void vm.refreshOpenCodeModels()}
              onRefreshUsage={() => void vm.refreshOpenCodeUsage()}
              onTestOpenCode={(token, model) => void vm.testOpenCode(token, model)}
              onSaveGithubToken={(token) =>
                void vm.saveSettingsPatch({ github_token: token }, 'main_settings_ai_toast_saved')
              }
            />
          ) : activeTab === 'storage' ? (
            <StorageSettingsTab
              settings={vm.state.settings}
              serverStatus={vm.state.serverStatus ?? sessionState.serverStatus}
              cloudStatus={vm.state.cloudStatus}
              cloudTestLoading={vm.state.cloudTestLoading}
              cloudTestResult={vm.state.cloudTestResult}
              cloudAuthLoading={vm.state.cloudAuthLoading}
              modeSwitchLoading={vm.state.storageSwitchLoading}
              modeSwitchError={vm.state.storageSwitchError}
              onSwitchMode={(mode) => void vm.switchStorageMode(mode)}
              onDismissSwitchError={vm.dismissStorageSwitchError}
              onSavePatch={(patch, toastKey) => void vm.saveSettingsPatch(patch, toastKey)}
              onStartOAuth={vm.startCloudOAuth}
              onExchangeOAuth={vm.exchangeCloudOAuth}
              onTestConnection={() => void vm.testCloudConnection()}
              onDisconnect={() => void vm.disconnectCloud()}
            />
          ) : activeTab === 'perf' ? (
            <PerformanceSettingsTab
              settings={vm.state.settings}
              serverStatus={vm.state.serverStatus ?? sessionState.serverStatus}
              onSavePatch={(patch, toastKey) => void vm.saveSettingsPatch(patch, toastKey)}
              onQuietRulesChange={vm.updateQuietRules}
            />
          ) : activeTab === 'consoles' ? (
            <ConsolesSettingsTab
              settings={vm.state.settings}
              consoles={vm.state.consoles}
              uploadingKeysConsoleId={vm.state.uploadingKeysConsoleId}
              onToggleTargetOs={(os, enabled) => {
                const cur = vm.state.settings!.target_os;
                void vm.saveSettingsPatch(
                  {
                    target_os: {
                      windows: os === 'windows' ? enabled : Boolean(cur.windows),
                      linux: os === 'linux' ? enabled : Boolean(cur.linux),
                      steamdeck: os === 'steamdeck' ? enabled : Boolean(cur.steamdeck),
                      macos: Boolean(cur.macos),
                    },
                  },
                  'main_settings_consoles_os_toast_saved',
                );
              }}
              onUploadConsoleKeys={(consoleId, file) =>
                void vm.uploadConsoleKeys(consoleId, file)
              }
            />
          ) : (
            <UsersSettingsTab
              currentUserId={user.id}
              users={vm.state.users}
              onOpenNewUser={vm.openNewUserModal}
              onToggleRole={(u) => void vm.toggleUserRole(u)}
              onToggleActive={(u) => void vm.toggleUserActive(u)}
              onDeleteUser={vm.requestDeleteUser}
            />
          )}
        </div>
      </div>

      {isAdmin ? (
        <>
          <NewUserModal
            open={vm.state.newUserModalOpen}
            isCreating={vm.state.isCreatingUser}
            onClose={vm.closeNewUserModal}
            onCreate={(req) => void vm.createUser(req)}
          />
          <ConfirmDialog
            open={vm.state.pendingDeleteUser !== null}
            title={t('main_settings_users_delete_confirm_title', {
              name: vm.state.pendingDeleteUser?.display_name ?? '',
            })}
            message={t('main_settings_users_delete_confirm_desc')}
            confirmLabel={t('common_delete')}
            loading={vm.state.isDeletingUser}
            onCancel={vm.dismissDeleteUser}
            onConfirm={() => void vm.confirmDeleteUser()}
          />
        </>
      ) : null}
    </div>
  );
}
