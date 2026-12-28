import type { AiConfig } from '../../src/data/model/AiConfig';
import type { AiConfigMode } from '../../src/data/model/AiConfigMode';
import type { AiModelsResponse } from '../../src/data/model/AiModelsResponse';
import type { AiProviderId } from '../../src/data/model/AiProviderId';
import type { AiProviderInfo } from '../../src/data/model/AiProviderInfo';
import type { AiTransportMode } from '../../src/data/model/AiTransportMode';
import type { AiUsageResponse } from '../../src/data/model/AiUsageResponse';
import type { AppSettings } from '../../src/data/model/AppSettings';
import type { CloudConfig } from '../../src/data/model/CloudConfig';
import type { CloudFileEntry } from '../../src/data/model/CloudFileEntry';
import type { CloudOAuthExchangeRequest } from '../../src/data/model/CloudOAuthExchangeRequest';
import type { CloudOAuthMode } from '../../src/data/model/CloudOAuthMode';
import type { CloudOAuthStartRequest } from '../../src/data/model/CloudOAuthStartRequest';
import type { CloudOAuthStartResponse } from '../../src/data/model/CloudOAuthStartResponse';
import type { CloudPickerSession } from '../../src/data/model/CloudPickerSession';
import type { CloudStatusResponse } from '../../src/data/model/CloudStatusResponse';
import type { CloudTestResponse } from '../../src/data/model/CloudTestResponse';
import type { OpenCodeModelsResponse } from '../../src/data/model/OpenCodeModelsResponse';
import type { OpenCodeUsageResponse } from '../../src/data/model/OpenCodeUsageResponse';
import type { ServerStatus } from '../../src/data/model/ServerStatus';
import type { StorageBackendMode } from '../../src/data/model/StorageBackendMode';
import type { TestAiRequest } from '../../src/data/model/TestAiRequest';
import type { TestOpenCodeResult } from '../../src/data/model/TestOpenCodeResult';
import type { UpdateSettingsRequest } from '../../src/data/model/UpdateSettingsRequest';
import type { UpdateUserAiRequest } from '../../src/data/model/UpdateUserAiRequest';
import type { UserAiSettingsResponse } from '../../src/data/model/UserAiSettingsResponse';
import type { WebdavConnectRequest } from '../../src/data/model/WebdavConnectRequest';
import type { WebdavConnectResponse } from '../../src/data/model/WebdavConnectResponse';
import { WEBDAV_TEST_STEPS } from '../../src/data/model/WebdavTestStep';
import { ApiError } from '../../src/data/remote/ApiError';
import type { SettingsRepository } from '../../src/data/repo/SettingsRepository';
import { FakeWebdavServer } from './FakeWebdavServer';

const DEFAULT_PROVIDER_MODELS: Record<AiProviderId, string[]> = {
  opencode: [
    'opencode/big-pickle',
    'opencode/deepseek-v4.1-flash-free',
    'opencode-go/deepseek-v4.1-flash',
    'opencode-go/deepseek-v4-pro',
  ],
  claude: ['claude-sonnet-4-5', 'claude-opus-4-1', 'claude-haiku-4-5'],
  openai: ['gpt-5.2-codex', 'gpt-5', 'o4-mini'],
  antigravity: ['gemini-2.5-pro', 'gemini-2.5-flash'],
  openrouter: ['anthropic/claude-sonnet-4.5', 'openai/gpt-5', 'google/gemini-2.5-pro'],
};

export class FakeSettingsRepository implements SettingsRepository {
  serverStatus: ServerStatus;
  settings: AppSettings & { cloud: CloudConfig; ai: AiConfig };
  userAi: AiConfig | null;
  aiProviders: AiProviderInfo[];
  cloudFiles: CloudFileEntry[];
  oauthBrokerAvailable: boolean;
  oauthBrokerOrigin: string;
  pickerSession: CloudPickerSession | null;
  /** Error of the server when it rejects a change of storage mode. */
  switchError: ApiError | null = null;
  /** The storage that `connectWebdav` finds. */
  webdavServer: FakeWebdavServer;
  /** False like a server that is older than WebDAV. */
  private offersWebdav: boolean;
  webdavConnectCalls: WebdavConnectRequest[] = [];
  listFilesCalls: { folderId?: string; query?: string }[] = [];
  /** The connections of the providers, which are kept while another one is active. */
  private googleConnected: boolean;
  private webdavPassword: string | null = null;
  startOAuthCalls: CloudOAuthStartRequest[] = [];
  exchangeCalls: {
    code?: string;
    handoff_token?: string;
    state?: string;
    mode?: CloudOAuthMode;
    redirect_uri?: string;
  }[] = [];

  constructor(options?: {
    serverStatus?: ServerStatus;
    settings?: AppSettings;
    userAi?: AiConfig | null;
    aiConfigMode?: AiConfigMode;
    cloudConnected?: boolean;
    cloudOAuthMode?: CloudOAuthMode;
    oauthBrokerAvailable?: boolean;
    oauthBrokerOrigin?: string;
    pickerSession?: CloudPickerSession | null;
    storageBackend?: StorageBackendMode;
    cloudFiles?: CloudFileEntry[];
    webdavServer?: FakeWebdavServer;
    offersWebdav?: boolean;
  }) {
    this.webdavServer = options?.webdavServer ?? new FakeWebdavServer();
    this.offersWebdav = options?.offersWebdav ?? true;
    this.googleConnected = options?.cloudConnected ?? false;
    this.serverStatus = options?.serverStatus ?? {
      version: 'v1.0.0',
      mode: 'idle',
      cpu_assigned: 4,
      cpu_total: 8,
      concurrency: 1,
      queue_count: 0,
      active_jobs: 0,
      quiet_active: false,
      quiet_resume_time: '23:00',
      runner_mode: 'local',
      target_os: { windows: true, linux: false, steamdeck: false, macos: false },
      storage: {
        total_bytes: 512 * 1024 ** 3,
        roms_bytes: 120 * 1024 ** 3,
        builds_bytes: 40 * 1024 ** 3,
        cache_bytes: 12 * 1024 ** 3,
        other_bytes: 0,
        free_bytes: 340 * 1024 ** 3,
        roms_same_disk: true,
        builds_same_disk: true,
        work_same_disk: true,
        data_dir: '/var/lib/recompilerr/data',
        roms_dir: '/var/lib/recompilerr/roms',
        builds_dir: '/var/lib/recompilerr/builds',
        work_dir: '/var/lib/recompilerr/work',
      },
    };
    const connected = options?.cloudConnected ?? false;
    const oauthMode: CloudOAuthMode = options?.cloudOAuthMode ?? 'custom';
    this.oauthBrokerAvailable = options?.oauthBrokerAvailable ?? false;
    this.oauthBrokerOrigin = options?.oauthBrokerOrigin ?? 'https://oauth.recompilerr.dev';
    this.pickerSession =
      options?.pickerSession !== undefined
        ? options.pickerSession
        : oauthMode === 'broker' || this.oauthBrokerAvailable
          ? {
              access_token: 'ya29.fake-picker-token',
              expires_in_secs: 3500,
              client_id: 'official-client.apps.googleusercontent.com',
              app_id: '123456789012',
              api_key: 'AIzaFakePickerKey',
            }
          : null;
    const defaultCloud: CloudConfig = {
      storage_backend: options?.storageBackend ?? 'local',
      active_provider: 'google_drive',
      oauth_mode: oauthMode,
      connected,
      account_email: connected ? 'gamer@gmail.com' : null,
      client_id:
        connected && oauthMode === 'custom' ? 'fake-client.apps.googleusercontent.com' : '',
      client_secret_set: connected && oauthMode === 'custom',
      client_secret_masked: connected && oauthMode === 'custom' ? 'GOCS****ret' : null,
      refresh_token_set: connected,
      zip_password_set: connected,
      zip_password_masked: connected ? '••••••' : null,
      roms_folder_name: 'Recompilerr/roms',
      builds_folder_name: 'Recompilerr/builds',
      exports_folder_name: 'Recompilerr/downloads',
    };
    const defaultAi: AiConfig = {
      provider: 'opencode',
      transport: 'cli',
      model: options?.settings?.opencode_model ?? 'opencode/big-pickle',
      connected: options?.settings?.opencode_connected ?? true,
      api_key_masked: options?.settings?.opencode_token_masked ?? 'oc_live_****90',
      api_key_set: options?.settings?.opencode_token_set ?? true,
      provider_keys_set: {
        opencode: options?.settings?.opencode_token_set ?? true,
        claude: false,
        openai: false,
        antigravity: false,
        openrouter: false,
      },
      provider_models: {
        opencode: options?.settings?.opencode_model ?? 'opencode/big-pickle',
      },
    };
    this.aiProviders = [
      {
        id: 'opencode',
        name: 'OpenCode',
        supported_transports: ['cli', 'api'],
        default_transport: 'cli',
        default_model: 'opencode/big-pickle',
        cli_binary: 'opencode',
        cli_detected: true,
        requires_api_key_in_api_mode: true,
        supports_usage_quota: true,
        has_subscription_tos_warning: false,
      },
      {
        id: 'claude',
        name: 'Claude (Anthropic)',
        supported_transports: ['cli', 'api'],
        default_transport: 'api',
        default_model: 'claude-sonnet-4-5',
        cli_binary: 'claude',
        cli_detected: false,
        requires_api_key_in_api_mode: true,
        supports_usage_quota: false,
        has_subscription_tos_warning: true,
      },
      {
        id: 'openai',
        name: 'OpenAI (Codex / API)',
        supported_transports: ['cli', 'api'],
        default_transport: 'api',
        default_model: 'gpt-5.2-codex',
        cli_binary: 'codex',
        cli_detected: false,
        requires_api_key_in_api_mode: true,
        supports_usage_quota: false,
        has_subscription_tos_warning: true,
      },
      {
        id: 'antigravity',
        name: 'Antigravity (Google / Gemini)',
        supported_transports: ['cli', 'api'],
        default_transport: 'api',
        default_model: 'gemini-2.5-pro',
        cli_binary: 'agy',
        cli_detected: false,
        requires_api_key_in_api_mode: true,
        supports_usage_quota: false,
        has_subscription_tos_warning: true,
      },
      {
        id: 'openrouter',
        name: 'OpenRouter',
        supported_transports: ['cli', 'api'],
        default_transport: 'api',
        default_model: 'anthropic/claude-sonnet-4.5',
        cli_binary: 'opencode',
        cli_detected: true,
        requires_api_key_in_api_mode: true,
        supports_usage_quota: true,
        has_subscription_tos_warning: false,
      },
    ];
    this.userAi = options?.userAi ?? null;
    const aiConfigMode: AiConfigMode =
      options?.aiConfigMode ?? options?.settings?.ai_config_mode ?? 'global';
    this.settings = options?.settings
      ? {
          ...options.settings,
          ai: options.settings.ai ?? defaultAi,
          ai_config_mode: aiConfigMode,
          cloud: options.settings.cloud ?? defaultCloud,
        }
      : {
          opencode_connected: true,
          opencode_model: 'opencode/big-pickle',
          opencode_fallback_model: 'auto',
          opencode_token_masked: 'oc_live_****90',
          opencode_token_set: true,
          github_token_masked: 'ghp_****aZ',
          github_token_set: true,
          cpu_assigned: 4,
          concurrency: 1,
          check_frequency: 'weekly',
          auto_recompile: false,
          retention: 'last2',
          build_cache_mode: 'automatic',
          quiet_enabled: true,
          quiet_rules: [
            { id: 'r1', start: '09:00', end: '23:00', days: ['L', 'M', 'X', 'J', 'V'] },
          ],
          target_os: { windows: true, linux: false, steamdeck: false, macos: false },
          ai: defaultAi,
          ai_config_mode: aiConfigMode,
          cloud: defaultCloud,
          api_auth_required: true,
          api_unauthenticated_admin_user_id: null,
          api_unauthenticated_admin_username: null,
          api_auth_forced_by_env: false,
        };
    this.cloudFiles = options?.cloudFiles ?? [
      {
        id: 'drive-folder-1',
        name: 'Switch ROMs',
        mime_type: 'application/vnd.google-apps.folder',
        is_folder: true,
        size_bytes: 0,
        modified_at: '2026-12-23T10:00:00Z',
      },
      {
        id: 'drive-file-1',
        name: 'Pikmin 4.zip',
        mime_type: 'application/zip',
        is_folder: false,
        size_bytes: 4_200_000_000,
        modified_at: '2026-12-23T11:00:00Z',
      },
      {
        id: 'drive-file-2',
        name: 'Kirby.ZIP',
        mime_type: 'application/octet-stream',
        is_folder: false,
        size_bytes: 1_000,
        modified_at: '2026-12-22T11:00:00Z',
      },
      {
        id: 'drive-file-3',
        name: 'Backup.zip.txt',
        mime_type: 'application/octet-stream',
        is_folder: false,
        size_bytes: 1_000,
        modified_at: '2026-12-22T11:00:00Z',
      },
    ];
  }

  async getServerStatus(): Promise<ServerStatus> {
    const { storage_backend, active_provider, connected } = this.settings.cloud;
    return {
      ...this.serverStatus,
      storage: { ...this.serverStatus.storage },
      storage_backend,
      active_cloud_provider: storage_backend === 'cloud' ? active_provider : null,
      cloud_connected: connected,
      ai_config_mode: this.settings.ai_config_mode ?? 'global',
    };
  }

  async getSettings(): Promise<AppSettings> {
    return {
      ...this.settings,
      quiet_rules: this.settings.quiet_rules.map((r) => ({ ...r, days: [...r.days] })),
      target_os: { ...this.settings.target_os },
      ai: {
        ...this.settings.ai,
        provider_keys_set: { ...(this.settings.ai.provider_keys_set ?? {}) },
        provider_models: { ...(this.settings.ai.provider_models ?? {}) },
      },
      cloud: { ...this.settings.cloud },
    };
  }

  async updateSettings(req: UpdateSettingsRequest): Promise<AppSettings> {
    const nextCloud = { ...this.settings.cloud };
    if (req.cloud_storage_backend !== undefined) {
      if (this.switchError) throw this.switchError;
      nextCloud.storage_backend = req.cloud_storage_backend;
    }
    if (req.cloud_active_provider !== undefined) {
      nextCloud.active_provider = req.cloud_active_provider;
      const isWebdav = req.cloud_active_provider === 'webdav';
      nextCloud.connected = isWebdav ? this.webdavPassword !== null : this.googleConnected;
      nextCloud.account_email = !nextCloud.connected
        ? null
        : isWebdav
          ? this.webdavAccount(nextCloud)
          : 'gamer@gmail.com';
    }
    if (req.cloud_client_id !== undefined) {
      nextCloud.client_id = req.cloud_client_id;
    }
    if (req.cloud_client_secret !== undefined) {
      nextCloud.client_secret_set = req.cloud_client_secret.length > 0;
      nextCloud.client_secret_masked = req.cloud_client_secret.length > 0 ? 'GOCS****ret' : null;
    }
    if (req.cloud_zip_password !== undefined) {
      nextCloud.zip_password_set = req.cloud_zip_password.length > 0;
      nextCloud.zip_password_masked = req.cloud_zip_password.length > 0 ? '••••••' : null;
    }
    if (req.cloud_encrypt_files !== undefined && nextCloud.webdav) {
      nextCloud.webdav = { ...nextCloud.webdav, encrypt_files: req.cloud_encrypt_files };
    }
    if (req.cloud_roms_folder_name !== undefined) {
      nextCloud.roms_folder_name = req.cloud_roms_folder_name;
    }
    if (req.cloud_builds_folder_name !== undefined) {
      nextCloud.builds_folder_name = req.cloud_builds_folder_name;
    }
    if (req.cloud_exports_folder_name !== undefined) {
      nextCloud.exports_folder_name = req.cloud_exports_folder_name;
    }

    const nextAi: AiConfig = {
      ...this.settings.ai,
      provider_keys_set: { ...(this.settings.ai.provider_keys_set ?? {}) },
      provider_models: { ...(this.settings.ai.provider_models ?? {}) },
    };
    if (req.ai_api_key?.trim().toLowerCase().startsWith('sk-ant-oat')) {
      throw new ApiError(
        400,
        'Anthropic consumer OAuth tokens (sk-ant-oat*) are prohibited in API mode.',
        'ai_consumer_oauth_token_prohibited',
      );
    }
    if (req.ai_provider !== undefined && req.ai_provider !== nextAi.provider) {
      nextAi.provider = req.ai_provider;
      nextAi.model =
        nextAi.provider_models?.[req.ai_provider] ?? DEFAULT_PROVIDER_MODELS[req.ai_provider][0];
      nextAi.api_key_set = Boolean(nextAi.provider_keys_set?.[req.ai_provider]);
      nextAi.api_key_masked = nextAi.api_key_set ? 'sk_****99' : null;
      nextAi.connected = nextAi.api_key_set;
    }
    if (req.ai_transport !== undefined) {
      nextAi.transport = req.ai_transport;
    }
    if (req.ai_model !== undefined) {
      nextAi.model = req.ai_model;
      if (nextAi.provider_models) nextAi.provider_models[nextAi.provider] = req.ai_model;
    }
    if (req.ai_api_key !== undefined) {
      const hasKey = req.ai_api_key.trim().length > 0;
      nextAi.api_key_set = hasKey;
      nextAi.api_key_masked = hasKey ? 'key_****88' : null;
      nextAi.connected = hasKey;
      if (nextAi.provider_keys_set) nextAi.provider_keys_set[nextAi.provider] = hasKey;
    }
    if (req.opencode_model !== undefined && nextAi.provider === 'opencode') {
      nextAi.model = req.opencode_model;
    }

    this.settings = {
      ...this.settings,
      opencode_model:
        req.opencode_model ??
        (nextAi.provider === 'opencode' ? nextAi.model : this.settings.opencode_model),
      opencode_fallback_model:
        req.opencode_fallback_model ?? this.settings.opencode_fallback_model,
      cpu_assigned: req.cpu_assigned ?? this.settings.cpu_assigned,
      concurrency: req.concurrency ?? this.settings.concurrency,
      check_frequency: req.check_frequency ?? this.settings.check_frequency,
      auto_recompile: req.auto_recompile ?? this.settings.auto_recompile,
      retention: req.retention ?? this.settings.retention,
      build_cache_mode: req.build_cache_mode ?? this.settings.build_cache_mode,
      quiet_enabled: req.quiet_enabled ?? this.settings.quiet_enabled,
      quiet_rules: req.quiet_rules ?? this.settings.quiet_rules,
      target_os: req.target_os ?? this.settings.target_os,
      ai: nextAi,
      ai_config_mode: req.ai_config_mode ?? this.settings.ai_config_mode ?? 'global',
      cloud: nextCloud,
      api_auth_required: req.api_auth_required ?? this.settings.api_auth_required,
      api_unauthenticated_admin_user_id:
        req.api_auth_required === false
          ? 'u-admin'
          : req.api_auth_required === true
            ? null
            : this.settings.api_unauthenticated_admin_user_id,
      api_unauthenticated_admin_username:
        req.api_auth_required === false
          ? 'admin'
          : req.api_auth_required === true
            ? null
            : this.settings.api_unauthenticated_admin_username,
    };
    if (req.cpu_assigned !== undefined) {
      this.serverStatus.cpu_assigned = req.cpu_assigned;
    }
    if (req.quiet_enabled !== undefined) {
      this.serverStatus.quiet_active = req.quiet_enabled;
    }
    return this.getSettings();
  }

  async listOpenCodeModels(): Promise<OpenCodeModelsResponse> {
    return {
      models: [
        'opencode/big-pickle',
        'opencode/deepseek-v4.1-flash-free',
        'opencode-go/deepseek-v4.1-flash',
        'opencode-go/deepseek-v4-pro',
      ],
      current_model: this.settings.opencode_model,
      source: 'cli',
    };
  }

  async getOpenCodeUsage(): Promise<OpenCodeUsageResponse> {
    return {
      quota_available: true,
      quota_source: 'opencode-go',
      quota_message: null,
      rolling_5h: {
        status: 'ok',
        used_percent: 30,
        remaining_percent: 70,
        resets_at: new Date(Date.now() + 3 * 3600 * 1000).toISOString(),
      },
      weekly: {
        status: 'ok',
        used_percent: 45,
        remaining_percent: 55,
        resets_at: new Date(Date.now() + 4 * 86400 * 1000).toISOString(),
      },
      monthly: {
        status: 'ok',
        used_percent: 20,
        remaining_percent: 80,
        resets_at: new Date(Date.now() + 14 * 86400 * 1000).toISOString(),
      },
      local_stats: {
        sessions: 6,
        prompts: 28,
        input_tokens: 180000,
        output_tokens: 42000,
        reasoning_tokens: 35000,
        cache_read_tokens: 920000,
        cost_usd: 1.25,
      },
      fetched_at: new Date().toISOString(),
    };
  }

  async testOpenCode(token?: string, model?: string): Promise<TestOpenCodeResult> {
    const ok = token === undefined ? this.settings.opencode_token_set : token.length >= 6;
    this.settings.opencode_connected = ok;
    if (ok && model) {
      this.settings.opencode_model = model;
    }
    return {
      ok,
      latency_ms: 42,
      message: ok ? 'Connected' : 'Invalid token',
      cli_detected: ok,
      provider: 'opencode',
      transport: 'cli',
    };
  }

  async listAiProviders(): Promise<AiProviderInfo[]> {
    return this.aiProviders.map((p) => ({ ...p }));
  }

  async listAiModels(
    provider: AiProviderId,
    transport: AiTransportMode,
  ): Promise<AiModelsResponse> {
    const models = DEFAULT_PROVIDER_MODELS[provider] ?? ['opencode/big-pickle'];
    return {
      provider,
      transport,
      models: [...models],
      current_model: this.settings.ai.provider_models?.[provider] ?? models[0],
      source: transport === 'api' ? 'api' : 'cli',
    };
  }

  async getAiUsage(
    provider: AiProviderId,
    transport: AiTransportMode,
  ): Promise<AiUsageResponse> {
    if (provider === 'opencode') {
      const oc = await this.getOpenCodeUsage();
      return {
        ...oc,
        provider: 'opencode',
        transport,
        key_usage_usd: null,
        key_limit_usd: null,
        key_remaining_usd: null,
      };
    }
    if (provider === 'openrouter') {
      return {
        provider: 'openrouter',
        transport,
        quota_available: true,
        quota_source: 'openrouter-key',
        quota_message: null,
        key_usage_usd: 3.15,
        key_limit_usd: 25.0,
        key_remaining_usd: 21.85,
        fetched_at: new Date().toISOString(),
      };
    }
    return {
      provider,
      transport,
      quota_available: false,
      quota_source: 'unavailable',
      quota_message: 'Remote usage quotas are not exposed by this provider API.',
      fetched_at: new Date().toISOString(),
    };
  }

  async testAiConnection(req: TestAiRequest): Promise<TestOpenCodeResult> {
    if (req.api_key?.trim().toLowerCase().startsWith('sk-ant-oat')) {
      throw new ApiError(
        400,
        'Anthropic consumer OAuth tokens (sk-ant-oat*) are prohibited in API mode.',
        'ai_consumer_oauth_token_prohibited',
      );
    }
    const provider = req.provider ?? this.settings.ai.provider;
    const transport = req.transport ?? this.settings.ai.transport;
    const keySet = Boolean(
      req.api_key?.trim() || this.settings.ai.provider_keys_set?.[provider],
    );
    const providerInfo = this.aiProviders.find((p) => p.id === provider);
    const ok = transport === 'api' ? keySet : Boolean(providerInfo?.cli_detected);
    return {
      ok,
      latency_ms: 38,
      message: ok ? `${provider} (${transport}) connected` : 'Connection check failed',
      cli_detected: Boolean(providerInfo?.cli_detected),
      provider,
      transport,
    };
  }

  private isUserAiConfigured(ai: AiConfig | null): boolean {
    if (!ai) return false;
    return Boolean(ai.api_key_set || ai.provider_keys_set?.[ai.provider]);
  }

  async getMyAiSettings(): Promise<UserAiSettingsResponse> {
    const mode = this.settings.ai_config_mode ?? 'global';
    if (mode === 'global') {
      return { mode: 'global', can_edit: false, configured: false, ai: null };
    }
    const ai: AiConfig = this.userAi
      ? {
          ...this.userAi,
          provider_keys_set: { ...(this.userAi.provider_keys_set ?? {}) },
          provider_models: { ...(this.userAi.provider_models ?? {}) },
        }
      : {
          provider: 'opencode',
          transport: 'cli',
          model: 'opencode/big-pickle',
          connected: false,
          api_key_masked: null,
          api_key_set: false,
          provider_keys_set: {},
          provider_models: {},
        };
    return {
      mode: 'per_user',
      can_edit: true,
      configured: this.isUserAiConfigured(this.userAi),
      ai,
    };
  }

  async updateMyAiSettings(req: UpdateUserAiRequest): Promise<UserAiSettingsResponse> {
    const mode = this.settings.ai_config_mode ?? 'global';
    if (mode !== 'per_user') {
      throw new ApiError(
        403,
        'Per-user AI agent configuration is disabled while the server enforces global mode.',
        'ai_per_user_disabled',
      );
    }
    if (req.api_key?.trim().toLowerCase().startsWith('sk-ant-oat')) {
      throw new ApiError(
        400,
        'Anthropic consumer OAuth tokens (sk-ant-oat*) are prohibited in API mode.',
        'ai_consumer_oauth_token_prohibited',
      );
    }
    const base: AiConfig = this.userAi
      ? {
          ...this.userAi,
          provider_keys_set: { ...(this.userAi.provider_keys_set ?? {}) },
          provider_models: { ...(this.userAi.provider_models ?? {}) },
        }
      : {
          provider: 'opencode',
          transport: 'cli',
          model: 'opencode/big-pickle',
          connected: false,
          api_key_masked: null,
          api_key_set: false,
          provider_keys_set: {},
          provider_models: {},
        };
    if (req.provider !== undefined && req.provider !== base.provider) {
      base.provider = req.provider;
      base.transport =
        req.transport ??
        this.aiProviders.find((p) => p.id === req.provider)?.default_transport ??
        'api';
      base.model =
        req.model ??
        base.provider_models?.[req.provider] ??
        DEFAULT_PROVIDER_MODELS[req.provider][0];
      base.api_key_set = Boolean(base.provider_keys_set?.[req.provider]);
      base.api_key_masked = base.api_key_set ? 'usr_****99' : null;
      base.connected = base.api_key_set;
    }
    if (req.transport !== undefined) {
      base.transport = req.transport;
    }
    if (req.model !== undefined) {
      base.model = req.model;
      base.provider_models = { ...(base.provider_models ?? {}), [base.provider]: req.model };
    }
    if (req.api_key !== undefined) {
      const hasKey = req.api_key.trim().length > 0;
      base.api_key_set = hasKey;
      base.api_key_masked = hasKey ? 'usr_****88' : null;
      base.connected = hasKey;
      base.provider_keys_set = { ...(base.provider_keys_set ?? {}), [base.provider]: hasKey };
    }
    this.userAi = base;
    return this.getMyAiSettings();
  }

  async clearMyAiSettings(): Promise<UserAiSettingsResponse> {
    const mode = this.settings.ai_config_mode ?? 'global';
    if (mode !== 'per_user') {
      throw new ApiError(
        403,
        'Per-user AI agent configuration is disabled while the server enforces global mode.',
        'ai_per_user_disabled',
      );
    }
    this.userAi = null;
    return this.getMyAiSettings();
  }

  async listMyAiProviders(): Promise<AiProviderInfo[]> {
    const mode = this.settings.ai_config_mode ?? 'global';
    if (mode !== 'per_user') {
      throw new ApiError(
        403,
        'Per-user AI agent configuration is disabled while the server enforces global mode.',
        'ai_per_user_disabled',
      );
    }
    return this.listAiProviders();
  }

  async listMyAiModels(
    provider?: AiProviderId,
    transport?: AiTransportMode,
  ): Promise<AiModelsResponse> {
    const mode = this.settings.ai_config_mode ?? 'global';
    if (mode !== 'per_user') {
      throw new ApiError(403, 'Per-user AI is disabled', 'ai_per_user_disabled');
    }
    const p = provider ?? this.userAi?.provider ?? 'opencode';
    const tr = transport ?? this.userAi?.transport ?? 'cli';
    const models = DEFAULT_PROVIDER_MODELS[p] ?? ['opencode/big-pickle'];
    return {
      provider: p,
      transport: tr,
      models: [...models],
      current_model: this.userAi?.model ?? models[0],
      source: tr === 'api' ? 'api' : 'cli',
    };
  }

  async getMyAiUsage(
    provider?: AiProviderId,
    transport?: AiTransportMode,
  ): Promise<AiUsageResponse> {
    const mode = this.settings.ai_config_mode ?? 'global';
    if (mode !== 'per_user') {
      throw new ApiError(403, 'Per-user AI is disabled', 'ai_per_user_disabled');
    }
    const p = provider ?? this.userAi?.provider ?? 'opencode';
    const tr = transport ?? this.userAi?.transport ?? 'cli';
    return this.getAiUsage(p, tr);
  }

  async testMyAiConnection(req: TestAiRequest): Promise<TestOpenCodeResult> {
    const mode = this.settings.ai_config_mode ?? 'global';
    if (mode !== 'per_user') {
      throw new ApiError(403, 'Per-user AI is disabled', 'ai_per_user_disabled');
    }
    if (req.api_key?.trim().toLowerCase().startsWith('sk-ant-oat')) {
      throw new ApiError(
        400,
        'Anthropic consumer OAuth tokens (sk-ant-oat*) are prohibited in API mode.',
        'ai_consumer_oauth_token_prohibited',
      );
    }
    const provider = req.provider ?? this.userAi?.provider ?? 'opencode';
    const transport = req.transport ?? this.userAi?.transport ?? 'cli';
    const keySet = Boolean(
      req.api_key?.trim() || this.userAi?.provider_keys_set?.[provider],
    );
    const providerInfo = this.aiProviders.find((p) => p.id === provider);
    const ok = transport === 'api' ? keySet : Boolean(providerInfo?.cli_detected && keySet);
    if (ok && req.persist) {
      await this.updateMyAiSettings({
        provider,
        transport,
        model: req.model,
        api_key: req.api_key,
      });
    }
    return {
      ok,
      latency_ms: 29,
      message: ok ? `Personal ${provider} (${transport}) connected` : 'Personal key check failed',
      cli_detected: Boolean(providerInfo?.cli_detected),
      provider,
      transport,
    };
  }

  async getCloudStatus(): Promise<CloudStatusResponse> {
    const isWebdav = this.settings.cloud.active_provider === 'webdav';
    const { webdav } = this.settings.cloud;
    const oauthMode = this.settings.cloud.oauth_mode ?? 'custom';
    const pickerAvailable =
      !isWebdav &&
      this.settings.cloud.connected &&
      ((oauthMode === 'broker' && this.oauthBrokerAvailable) || this.pickerSession !== null);
    return {
      active_provider: this.settings.cloud.active_provider,
      storage_backend: this.settings.cloud.storage_backend,
      oauth_mode: oauthMode,
      oauth_broker_available: this.oauthBrokerAvailable,
      picker_available: pickerAvailable,
      connected: this.settings.cloud.connected,
      account_email: this.settings.cloud.account_email,
      zip_password_set: this.settings.cloud.zip_password_set,
      roms_folder_name: this.settings.cloud.roms_folder_name,
      builds_folder_name: this.settings.cloud.builds_folder_name,
      exports_folder_name: this.settings.cloud.exports_folder_name,
      providers: [
        {
          id: 'google_drive',
          name: 'Google Drive',
          short_name: 'Drive',
          enabled: true,
          future: false,
          connected: !isWebdav && this.settings.cloud.connected,
          has_connection: isWebdav ? this.googleConnected : this.settings.cloud.connected,
          account_email: isWebdav ? null : this.settings.cloud.account_email,
          supports_primary_storage: true,
          supports_direct_transfer: true,
        },
        {
          id: 'webdav',
          name: 'WebDAV',
          short_name: 'WebDAV',
          enabled: this.offersWebdav,
          future: !this.offersWebdav,
          connected: isWebdav && this.settings.cloud.connected,
          has_connection: this.webdavPassword !== null,
          account_email: this.webdavPassword === null ? null : this.webdavAccount(),
          supports_primary_storage: this.offersWebdav,
          supports_direct_transfer: this.offersWebdav,
        },
        {
          id: 'dropbox',
          name: 'Dropbox',
          short_name: 'Dropbox',
          enabled: false,
          future: true,
          connected: false,
          account_email: null,
          supports_primary_storage: false,
          supports_direct_transfer: false,
        },
        {
          id: 'onedrive',
          name: 'OneDrive',
          short_name: 'OneDrive',
          enabled: false,
          future: true,
          connected: false,
          account_email: null,
          supports_primary_storage: false,
          supports_direct_transfer: false,
        },
      ],
      webdav: webdav
        ? {
            url: webdav.url,
            username: webdav.username,
            root_folder: webdav.root_folder,
            storage_id: webdav.storage_id,
            connected: isWebdav && this.settings.cloud.connected,
            has_ca_certificate: Boolean(webdav.ca_certificate),
            insecure_http: webdav.url.startsWith('http://'),
            encrypt_files: webdav.encrypt_files,
            uploads_in_parts: this.webdavServer.uploadsInParts,
          }
        : null,
    };
  }

  private webdavAccount(cloud = this.settings.cloud): string | null {
    return cloud.webdav ? `${cloud.webdav.username}@${new URL(cloud.webdav.url).host}` : null;
  }

  async connectWebdav(
    req: WebdavConnectRequest,
    signal?: AbortSignal,
  ): Promise<WebdavConnectResponse> {
    this.webdavConnectCalls.push(req);
    signal?.throwIfAborted();
    const server = this.webdavServer;
    if (!this.offersWebdav) throw new ApiError(400, 'raw', 'cloud_provider_not_enabled');
    const saved = this.settings.cloud.webdav;
    const isSameAccount =
      saved && new URL(saved.url).origin === new URL(req.url).origin && saved.username === req.username;
    const password = req.password ?? (isSameAccount ? this.webdavPassword : null);
    if (!password) throw new ApiError(400, 'raw', 'cloud_password_required');
    const encrypts = req.encrypt_files ?? (isSameAccount ? saved.encrypt_files : false);
    const storageId = server.connect(req, password, saved?.storage_id ?? null);

    this.webdavPassword = password;
    this.settings.cloud.webdav = {
      url: req.url,
      username: req.username,
      root_folder: `/${(req.root_folder ?? 'Recompilerr').replace(/^\/+/, '')}`,
      storage_id: storageId,
      ca_certificate: (req.ca_certificate ?? (isSameAccount ? saved.ca_certificate : '')) || null,
      encrypt_files: encrypts,
    };
    this.settings.cloud.active_provider = 'webdav';
    this.settings.cloud.connected = true;
    this.settings.cloud.account_email = this.webdavAccount();
    return {
      settings: await this.getSettings(),
      is_new_storage: saved?.storage_id !== storageId,
      insecure_http: req.url.startsWith('http://'),
      steps: [...WEBDAV_TEST_STEPS],
      storage_used_bytes: server.usedBytes,
      storage_limit_bytes: server.limitBytes,
    };
  }

  async startCloudOAuth(params: CloudOAuthStartRequest): Promise<CloudOAuthStartResponse> {
    this.startOAuthCalls.push(params);
    const hasCustomInputs = Boolean(params.client_id?.trim() || params.client_secret?.trim());
    const mode: CloudOAuthMode =
      params.mode ?? (hasCustomInputs ? 'custom' : this.oauthBrokerAvailable ? 'broker' : 'custom');

    if (mode === 'broker') {
      if (!this.oauthBrokerAvailable) {
        throw new ApiError(
          400,
          'Managed Google Drive OAuth broker is not configured.',
          'cloud_oauth_broker_unavailable',
        );
      }
      const state = 'rc-fake-broker-state';
      const returnParam = params.return_url
        ? `&return_url=${encodeURIComponent(params.return_url)}`
        : '';
      return {
        auth_url: `${this.oauthBrokerOrigin}/google/start?state=${state}&mode=${params.handoff_mode ?? 'popup'}${returnParam}`,
        redirect_uri: params.return_url ?? '',
        state,
        mode: 'broker',
        broker_origin: this.oauthBrokerOrigin,
      };
    }

    if (params.client_id) {
      this.settings.cloud.client_id = params.client_id;
    }
    if (params.client_secret) {
      this.settings.cloud.client_secret_set = true;
      this.settings.cloud.client_secret_masked = 'GOCS****ret';
    }
    return {
      auth_url: 'https://accounts.google.com/o/oauth2/v2/auth?client_id=fake',
      redirect_uri: params.redirect_uri ?? 'http://localhost',
      state: 'fake-state',
      mode: 'custom',
      broker_origin: null,
    };
  }

  async exchangeCloudOAuth(params: CloudOAuthExchangeRequest): Promise<AppSettings> {
    const mode: CloudOAuthMode =
      params.mode ?? (params.handoff_token?.trim() ? 'broker' : 'custom');
    const call: {
      code?: string;
      handoff_token?: string;
      state?: string;
      mode?: CloudOAuthMode;
      redirect_uri?: string;
    } = {};
    if (params.code !== undefined) call.code = params.code;
    if (params.handoff_token !== undefined) call.handoff_token = params.handoff_token;
    if (params.state !== undefined) call.state = params.state;
    if (params.mode !== undefined) call.mode = params.mode;
    if (params.redirect_uri !== undefined) call.redirect_uri = params.redirect_uri;
    this.exchangeCalls.push(call);
    this.googleConnected = true;
    this.settings.cloud.active_provider = 'google_drive';
    this.settings.cloud.connected = true;
    this.settings.cloud.oauth_mode = mode;
    this.settings.cloud.refresh_token_set = true;
    this.settings.cloud.account_email = 'gamer@gmail.com';
    return this.getSettings();
  }

  async createCloudPickerSession(): Promise<CloudPickerSession> {
    if (!this.settings.cloud.connected) {
      throw new ApiError(400, 'Google Drive is not connected.', 'cloud_not_connected');
    }
    if (!this.pickerSession) {
      throw new ApiError(400, 'Google Picker is not configured.', 'cloud_picker_unavailable');
    }
    return { ...this.pickerSession };
  }

  async testCloudConnection(_signal?: AbortSignal): Promise<CloudTestResponse> {
    const { webdav } = this.settings.cloud;
    if (this.settings.cloud.active_provider === 'webdav' && webdav) {
      const quota = {
        storage_used_bytes: this.webdavServer.usedBytes,
        storage_limit_bytes: this.webdavServer.limitBytes,
      };
      try {
        this.webdavServer.connect(
          { url: webdav.url, username: webdav.username, root_folder: webdav.root_folder },
          this.webdavPassword ?? '',
          webdav.storage_id,
        );
        return { ok: true, email: null, display_name: null, message: 'raw', ...quota };
      } catch (err) {
        const { code, params, message } = err as ApiError;
        return { ok: false, email: null, display_name: null, message, code, params };
      }
    }
    return {
      ok: this.settings.cloud.connected,
      email: this.settings.cloud.account_email,
      display_name: this.settings.cloud.connected ? 'Gamer Drive' : null,
      storage_used_bytes: 12 * 1024 ** 3,
      storage_limit_bytes: 100 * 1024 ** 3,
      message: this.settings.cloud.connected
        ? 'Connected to Google Drive as gamer@gmail.com'
        : 'Not connected',
    };
  }

  async disconnectCloud(): Promise<AppSettings> {
    if (this.settings.cloud.active_provider === 'webdav') {
      this.webdavPassword = null;
      return this.updateSettings({
        cloud_active_provider: 'google_drive',
        cloud_storage_backend: 'local',
      });
    }
    this.googleConnected = false;
    this.settings.cloud.connected = false;
    this.settings.cloud.oauth_mode = 'custom';
    this.settings.cloud.refresh_token_set = false;
    this.settings.cloud.account_email = null;
    this.settings.cloud.storage_backend = 'local';
    return this.getSettings();
  }

  async listCloudFiles(folderId?: string, query?: string): Promise<CloudFileEntry[]> {
    this.listFilesCalls.push({ folderId, query });
    if (!query?.trim()) {
      return [...this.cloudFiles];
    }
    const q = query.trim().toLowerCase();
    return this.cloudFiles.filter((entry) => entry.name.toLowerCase().includes(q));
  }
}
