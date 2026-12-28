import { useNavigate, useParams } from 'react-router-dom';
import type { SettingsTabId } from '../../../data/model/SettingsTabId';
import { useI18n } from '../../../i18n/useI18n';
import { AppLogger } from '../../../util/AppLogger';
import { RecompilerrTestTags } from '../../../util/RecompilerrTestTags';
import { useSession } from '../../app/useSession';
import { AuthRoute } from '../../auth/route/AuthRoute';
import { AppButton } from '../../components/AppButton';
import { ConfirmDialog } from '../../components/ConfirmDialog';
import { EmptyState } from '../../components/EmptyState';
import { MainRoute } from '../route/MainRoute';
import { AccountSettingsTab } from './components/AccountSettingsTab';
import { AiConfigModeCard } from './components/AiConfigModeCard';
import { AiSettingsTab } from './components/AiSettingsTab';
import { ApiAccessSettingsTab } from './components/ApiAccessSettingsTab';
import { ConsolesSettingsTab } from './components/ConsolesSettingsTab';
import { NewUserModal } from './components/NewUserModal';
import { PerformanceSettingsTab } from './components/PerformanceSettingsTab';
import { SettingsSkeleton } from './components/SettingsSkeleton';
import { SettingsTabsNav } from './components/SettingsTabsNav';
import { StorageSettingsTab } from './components/StorageSettingsTab';
import { UserAiSettingsTab } from './components/UserAiSettingsTab';
import { UsersSettingsTab } from './components/UsersSettingsTab';
import { useSettingsViewModel } from './useSettingsViewModel';

const TAG = 'SettingsScreen';
const VALID_TABS: SettingsTabId[] = ['account', 'ai', 'api', 'storage', 'perf', 'consoles', 'users'];

export function SettingsScreen() {
  const { tab } = useParams<{ tab?: string }>();
  const navigate = useNavigate();
  const { state: sessionState, isAdmin, logout } = useSession();
  const { t } = useI18n();

  const requestedTab: SettingsTabId = VALID_TABS.includes(tab as SettingsTabId)
    ? (tab as SettingsTabId)
    : 'account';
  const activeTab: SettingsTabId = isAdmin || requestedTab === 'ai' ? requestedTab : 'account';

  AppLogger.trace(TAG, `SettingsScreen - rendering tab=${activeTab}`);
  const vm = useSettingsViewModel(isAdmin);
  const { settings } = vm;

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
          ) : !isAdmin && activeTab === 'ai' ? (
            vm.state.userAiLoading ? (
              <SettingsSkeleton />
            ) : (
              <UserAiSettingsTab
                userAiSettings={vm.state.userAiSettings}
                aiProviders={vm.state.aiProviders}
                models={vm.state.userAiModels}
                modelsSource={vm.state.userAiModelsSource}
                modelsLoading={vm.state.userAiModelsLoading}
                modelsFailed={vm.state.userAiModelsFailed}
                usage={vm.state.userAiUsage}
                usageLoading={vm.state.userAiUsageLoading}
                usageFailed={vm.state.userAiUsageFailed}
                isSavingToken={vm.isPending('user-ai-token')}
                isSavingModel={vm.isPending('user-ai-model')}
                isClearing={vm.isPending('user-ai-clear')}
                testLoading={vm.state.userAiTestLoading}
                testResult={vm.state.userAiTestResult}
                onSelectProvider={(provider) => {
                  const provInfo = vm.state.aiProviders.find((p) => p.id === provider);
                  void vm.saveMyAiSettings(
                    'user-ai-provider',
                    { provider, transport: provInfo?.default_transport },
                    'main_settings_ai_toast_saved',
                  );
                }}
                onSelectTransport={(transport) =>
                  void vm.saveMyAiSettings(
                    'user-ai-transport',
                    { transport },
                    'main_settings_ai_toast_saved',
                  )
                }
                onSaveToken={(token) =>
                  vm.saveMyAiSettings(
                    'user-ai-token',
                    { api_key: token },
                    'main_settings_ai_toast_saved',
                  )
                }
                onSelectModel={(model) =>
                  void vm.saveMyAiSettings(
                    'user-ai-model',
                    { model },
                    'main_settings_ai_model_toast_saved',
                  )
                }
                onSaveCustomModel={(model) =>
                  vm.saveMyAiSettings(
                    'user-ai-model',
                    { model },
                    'main_settings_ai_model_toast_saved',
                  )
                }
                onClearSettings={vm.clearMyAiSettings}
                onRefreshModels={() => void vm.refreshMyAiModels()}
                onRefreshUsage={() => void vm.refreshMyAiUsage()}
                onTestConnection={(token, model) => void vm.testMyAiConnection(token, model)}
              />
            )
          ) : vm.state.isLoading ? (
            <SettingsSkeleton />
          ) : !settings ? (
            <EmptyState
              icon="alertCircle"
              title={t('main_settings_error_load')}
              description={vm.state.loadError ?? t('common_unknown_error')}
              testId={RecompilerrTestTags.MAIN_SETTINGS_LOAD_ERROR}
              action={
                <AppButton variant="secondary" icon="refresh" onClick={() => void vm.reload()}>
                  <span>{t('common_retry')}</span>
                </AppButton>
              }
            />
          ) : activeTab === 'ai' ? (
            <div className="od-stack" style={{ '--od-gap': '18px' } as React.CSSProperties}>
              <AiConfigModeCard
                mode={settings.ai_config_mode ?? 'global'}
                buildsIsolated={(vm.state.serverStatus ?? sessionState.serverStatus)?.builds_isolated}
                isSaving={vm.isPending('ai-config-mode')}
                onSelectMode={(mode) =>
                  void vm.saveSettings(
                    'ai-config-mode',
                    { ai_config_mode: mode },
                    'main_settings_ai_mode_toast_saved',
                  )
                }
              />
              {(settings.ai_config_mode ?? 'global') === 'per_user' ? (
                <UserAiSettingsTab
                  userAiSettings={vm.state.userAiSettings}
                  aiProviders={vm.state.aiProviders}
                  models={vm.state.userAiModels}
                  modelsSource={vm.state.userAiModelsSource}
                  modelsLoading={vm.state.userAiModelsLoading}
                  modelsFailed={vm.state.userAiModelsFailed}
                  usage={vm.state.userAiUsage}
                  usageLoading={vm.state.userAiUsageLoading}
                  usageFailed={vm.state.userAiUsageFailed}
                  isSavingToken={vm.isPending('user-ai-token')}
                  isSavingModel={vm.isPending('user-ai-model')}
                  isClearing={vm.isPending('user-ai-clear')}
                  testLoading={vm.state.userAiTestLoading}
                  testResult={vm.state.userAiTestResult}
                  isAdminSection
                  onSelectProvider={(provider) => {
                    const provInfo = vm.state.aiProviders.find((p) => p.id === provider);
                    void vm.saveMyAiSettings(
                      'user-ai-provider',
                      { provider, transport: provInfo?.default_transport },
                      'main_settings_ai_toast_saved',
                    );
                  }}
                  onSelectTransport={(transport) =>
                    void vm.saveMyAiSettings(
                      'user-ai-transport',
                      { transport },
                      'main_settings_ai_toast_saved',
                    )
                  }
                  onSaveToken={(token) =>
                    vm.saveMyAiSettings(
                      'user-ai-token',
                      { api_key: token },
                      'main_settings_ai_toast_saved',
                    )
                  }
                  onSelectModel={(model) =>
                    void vm.saveMyAiSettings(
                      'user-ai-model',
                      { model },
                      'main_settings_ai_model_toast_saved',
                    )
                  }
                  onSaveCustomModel={(model) =>
                    vm.saveMyAiSettings(
                      'user-ai-model',
                      { model },
                      'main_settings_ai_model_toast_saved',
                    )
                  }
                  onClearSettings={vm.clearMyAiSettings}
                  onRefreshModels={() => void vm.refreshMyAiModels()}
                  onRefreshUsage={() => void vm.refreshMyAiUsage()}
                  onTestConnection={(token, model) => void vm.testMyAiConnection(token, model)}
                />
              ) : null}
              <AiSettingsTab
              settings={settings}
              aiProviders={vm.state.aiProviders}
              opencodeModels={vm.state.opencodeModels}
              opencodeModelsSource={vm.state.opencodeModelsSource}
              opencodeModelsLoading={vm.state.opencodeModelsLoading}
              opencodeModelsFailed={vm.state.opencodeModelsFailed}
              opencodeUsage={vm.state.opencodeUsage}
              opencodeUsageLoading={vm.state.opencodeUsageLoading}
              opencodeUsageFailed={vm.state.opencodeUsageFailed}
              isSavingOpenCodeToken={vm.isPending('opencode-token')}
              isSavingModel={vm.isPending('opencode-model')}
              isSavingFallbackModel={vm.isPending('opencode-fallback-model')}
              isSavingGithubToken={vm.isPending('github-token')}
              aiTestLoading={vm.state.aiTestLoading}
              aiTestResult={vm.state.aiTestResult}
              onSelectProvider={(provider) => {
                const provInfo = vm.state.aiProviders.find((p) => p.id === provider);
                void vm.saveSettings(
                  'ai-provider',
                  {
                    ai_provider: provider,
                    ai_transport: provInfo?.default_transport,
                  },
                  'main_settings_ai_toast_saved',
                );
              }}
              onSelectTransport={(transport) =>
                void vm.saveSettings(
                  'ai-transport',
                  { ai_transport: transport },
                  'main_settings_ai_toast_saved',
                )
              }
              onSaveOpenCodeToken={(token) => {
                const activeProvider = settings.ai?.provider ?? 'opencode';
                return vm.saveSettings(
                  'opencode-token',
                  activeProvider === 'opencode'
                    ? { opencode_token: token, ai_api_key: token }
                    : { ai_api_key: token },
                  'main_settings_ai_toast_saved',
                );
              }}
              onSelectOpenCodeModel={(model) => {
                const activeProvider = settings.ai?.provider ?? 'opencode';
                if (activeProvider === 'opencode') {
                  vm.adjustSettings({ opencode_model: model }, 'main_settings_ai_model_toast_saved');
                } else {
                  void vm.saveSettings(
                    'opencode-model',
                    { ai_model: model },
                    'main_settings_ai_model_toast_saved',
                  );
                }
              }}
              onSaveCustomModel={(model) => {
                const activeProvider = settings.ai?.provider ?? 'opencode';
                return vm.saveSettings(
                  'opencode-model',
                  activeProvider === 'opencode'
                    ? { opencode_model: model, ai_model: model }
                    : { ai_model: model },
                  'main_settings_ai_model_toast_saved',
                );
              }}
              onSelectFallbackModel={(model) =>
                vm.adjustSettings(
                  { opencode_fallback_model: model },
                  'main_settings_ai_fallback_toast_saved',
                )
              }
              onSaveCustomFallbackModel={(model) =>
                vm.saveSettings(
                  'opencode-fallback-model',
                  { opencode_fallback_model: model },
                  'main_settings_ai_fallback_toast_saved',
                )
              }
              onRefreshModels={() => void vm.refreshOpenCodeModels()}
              onRefreshUsage={() => void vm.refreshOpenCodeUsage()}
              onTestOpenCode={(token, model) => void vm.testOpenCode(token, model)}
              onSaveGithubToken={(token) =>
                vm.saveSettings(
                  'github-token',
                  { github_token: token },
                  'main_settings_ai_toast_saved',
                )
              }
            />
            </div>
          ) : activeTab === 'api' ? (
            <ApiAccessSettingsTab
              settings={settings}
              currentUsername={user.username}
              tokens={vm.state.apiTokens}
              isSavingPolicy={vm.isPending('api-auth-policy')}
              isCreatingToken={vm.isCreatingApiToken}
              isRevokingToken={vm.isRevokingApiToken}
              createModalOpen={vm.state.createApiTokenModalOpen}
              createdToken={vm.state.createdApiToken}
              onSetAuthRequired={(required) =>
                vm.saveSettings(
                  'api-auth-policy',
                  { api_auth_required: required },
                  'main_settings_api_policy_toast_saved',
                )
              }
              onOpenCreateModal={vm.openCreateApiTokenModal}
              onCloseCreateModal={vm.closeCreateApiTokenModal}
              onCreateToken={vm.createApiToken}
              onRevokeToken={vm.revokeApiToken}
            />
          ) : activeTab === 'storage' ? (
            <StorageSettingsTab
              settings={settings}
              serverStatus={vm.state.serverStatus ?? sessionState.serverStatus}
              cloudStatus={vm.state.cloudStatus}
              cloudTestLoading={vm.state.cloudTestLoading}
              cloudTestResult={vm.state.cloudTestResult}
              webdavOutcome={vm.state.webdavOutcome}
              isPending={vm.isPending}
              modeSwitchLoading={vm.state.storageSwitchLoading}
              modeSwitchError={vm.state.storageSwitchError}
              onSwitchMode={(mode, provider) => void vm.switchStorageMode(mode, provider)}
              onDismissSwitchError={vm.dismissStorageSwitchError}
              onSave={vm.saveSettings}
              onAdjust={vm.adjustSettings}
              onStartOAuth={vm.startCloudOAuth}
              onExchangeOAuth={vm.exchangeCloudOAuth}
              onTestConnection={() => void vm.testCloudConnection()}
              onDisconnect={() => void vm.disconnectCloud()}
              onConnectWebdav={vm.connectWebdav}
              onCancelWebdavTest={vm.cancelWebdavTest}
              onDismissWebdavOutcome={vm.dismissWebdavOutcome}
            />
          ) : activeTab === 'perf' ? (
            <PerformanceSettingsTab
              settings={settings}
              serverStatus={vm.state.serverStatus ?? sessionState.serverStatus}
              onAdjust={vm.adjustSettings}
            />
          ) : activeTab === 'consoles' ? (
            <ConsolesSettingsTab
              settings={settings}
              consoles={vm.state.consoles}
              savedTargetOs={vm.state.settings?.target_os ?? settings.target_os}
              isUploadingKeys={vm.isUploadingKeys}
              firmwareUploads={vm.state.firmwareUploads}
              isDeletingFirmware={vm.isDeletingFirmware}
              onUploadConsoleFirmware={(consoleId, file) =>
                void vm.uploadConsoleFirmware(consoleId, file)
              }
              onDeleteConsoleFirmware={(consoleId) => void vm.deleteConsoleFirmware(consoleId)}
              onToggleTargetOs={(os, enabled) => {
                const cur = settings.target_os;
                vm.adjustSettings(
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
              aiConfigMode={settings.ai_config_mode ?? 'global'}
              userAction={vm.userAction}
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
            loading={vm.isDeletingUser}
            onCancel={vm.dismissDeleteUser}
            onConfirm={() => void vm.confirmDeleteUser()}
          />
        </>
      ) : null}
    </div>
  );
}
