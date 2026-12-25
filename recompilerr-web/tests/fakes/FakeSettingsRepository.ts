import type { AppSettings } from '../../src/data/model/AppSettings';
import type { CloudConfig } from '../../src/data/model/CloudConfig';
import type { CloudFileEntry } from '../../src/data/model/CloudFileEntry';
import type { CloudOAuthStartResponse } from '../../src/data/model/CloudOAuthStartResponse';
import type { CloudProviderId } from '../../src/data/model/CloudProviderId';
import type { CloudStatusResponse } from '../../src/data/model/CloudStatusResponse';
import type { CloudTestResponse } from '../../src/data/model/CloudTestResponse';
import type { OpenCodeModelsResponse } from '../../src/data/model/OpenCodeModelsResponse';
import type { OpenCodeUsageResponse } from '../../src/data/model/OpenCodeUsageResponse';
import type { ServerStatus } from '../../src/data/model/ServerStatus';
import type { StorageBackendMode } from '../../src/data/model/StorageBackendMode';
import type { TestOpenCodeResult } from '../../src/data/model/TestOpenCodeResult';
import type { UpdateSettingsRequest } from '../../src/data/model/UpdateSettingsRequest';
import type { ApiError } from '../../src/data/remote/ApiError';
import type { SettingsRepository } from '../../src/data/repo/SettingsRepository';

export class FakeSettingsRepository implements SettingsRepository {
  serverStatus: ServerStatus;
  settings: AppSettings & { cloud: CloudConfig };
  cloudFiles: CloudFileEntry[];
  /** Error of the server when it rejects a change of storage mode. */
  switchError: ApiError | null = null;
  exchangeCalls: { code: string; redirect_uri?: string }[] = [];

  constructor(options?: {
    serverStatus?: ServerStatus;
    settings?: AppSettings;
    cloudConnected?: boolean;
    storageBackend?: StorageBackendMode;
    cloudFiles?: CloudFileEntry[];
  }) {
    this.serverStatus = options?.serverStatus ?? {
      version: 'v1.0.0',
      mode: 'idle',
      cpu_assigned: 4,
      cpu_total: 8,
      concurrency: 1,
      queue_count: 0,
      quiet_active: false,
      quiet_resume_time: '23:00',
      runner_mode: 'local',
      target_os: { windows: true, linux: false, steamdeck: false, macos: false },
      storage: {
        total_bytes: 512 * 1024 ** 3,
        roms_bytes: 120 * 1024 ** 3,
        builds_bytes: 40 * 1024 ** 3,
        cache_bytes: 12 * 1024 ** 3,
        free_bytes: 340 * 1024 ** 3,
        data_dir: '/var/lib/recompilerr/data',
        roms_dir: '/var/lib/recompilerr/roms',
        builds_dir: '/var/lib/recompilerr/builds',
        work_dir: '/var/lib/recompilerr/work',
      },
    };
    const connected = options?.cloudConnected ?? false;
    const defaultCloud: CloudConfig = {
      storage_backend: options?.storageBackend ?? 'local',
      active_provider: 'google_drive',
      connected,
      account_email: connected ? 'gamer@gmail.com' : null,
      client_id: connected ? 'fake-client.apps.googleusercontent.com' : '',
      client_secret_set: connected,
      client_secret_masked: connected ? 'GOCS****ret' : null,
      refresh_token_set: connected,
      zip_password_set: connected,
      zip_password_masked: connected ? '••••••' : null,
      roms_folder_name: 'Recompilerr/roms',
      builds_folder_name: 'Recompilerr/builds',
      exports_folder_name: 'Recompilerr/downloads',
    };
    this.settings = options?.settings
      ? { ...options.settings, cloud: options.settings.cloud ?? defaultCloud }
      : {
          opencode_connected: true,
          opencode_model: 'opencode/big-pickle',
          opencode_token_masked: 'oc_live_****90',
          opencode_token_set: true,
          github_token_masked: 'ghp_****aZ',
          github_token_set: true,
          cpu_assigned: 4,
          concurrency: 1,
          check_frequency: 'weekly',
          auto_recompile: false,
          retention: 'last2',
          quiet_enabled: true,
          quiet_rules: [
            { id: 'r1', start: '09:00', end: '23:00', days: ['L', 'M', 'X', 'J', 'V'] },
          ],
          target_os: { windows: true, linux: false, steamdeck: false, macos: false },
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
    };
  }

  async getSettings(): Promise<AppSettings> {
    return {
      ...this.settings,
      quiet_rules: this.settings.quiet_rules.map((r) => ({ ...r, days: [...r.days] })),
      target_os: { ...this.settings.target_os },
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
    if (req.cloud_roms_folder_name !== undefined) {
      nextCloud.roms_folder_name = req.cloud_roms_folder_name;
    }
    if (req.cloud_builds_folder_name !== undefined) {
      nextCloud.builds_folder_name = req.cloud_builds_folder_name;
    }
    if (req.cloud_exports_folder_name !== undefined) {
      nextCloud.exports_folder_name = req.cloud_exports_folder_name;
    }

    this.settings = {
      ...this.settings,
      opencode_model: req.opencode_model ?? this.settings.opencode_model,
      cpu_assigned: req.cpu_assigned ?? this.settings.cpu_assigned,
      concurrency: req.concurrency ?? this.settings.concurrency,
      check_frequency: req.check_frequency ?? this.settings.check_frequency,
      auto_recompile: req.auto_recompile ?? this.settings.auto_recompile,
      retention: req.retention ?? this.settings.retention,
      quiet_enabled: req.quiet_enabled ?? this.settings.quiet_enabled,
      quiet_rules: req.quiet_rules ?? this.settings.quiet_rules,
      target_os: req.target_os ?? this.settings.target_os,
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
    };
  }

  async getCloudStatus(): Promise<CloudStatusResponse> {
    return {
      active_provider: this.settings.cloud.active_provider,
      storage_backend: this.settings.cloud.storage_backend,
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
          connected: this.settings.cloud.connected,
          account_email: this.settings.cloud.account_email,
          supports_primary_storage: true,
          supports_direct_transfer: true,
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
    };
  }

  async startCloudOAuth(params: {
    provider_id?: CloudProviderId;
    client_id?: string;
    client_secret?: string;
    redirect_uri?: string;
  }): Promise<CloudOAuthStartResponse> {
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
    };
  }

  async exchangeCloudOAuth(params: {
    provider_id?: CloudProviderId;
    code: string;
    redirect_uri?: string;
  }): Promise<AppSettings> {
    this.exchangeCalls.push({ code: params.code, redirect_uri: params.redirect_uri });
    this.settings.cloud.connected = true;
    this.settings.cloud.refresh_token_set = true;
    this.settings.cloud.account_email = 'gamer@gmail.com';
    return this.getSettings();
  }

  async testCloudConnection(): Promise<CloudTestResponse> {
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
    this.settings.cloud.connected = false;
    this.settings.cloud.refresh_token_set = false;
    this.settings.cloud.account_email = null;
    this.settings.cloud.storage_backend = 'local';
    return this.getSettings();
  }

  async listCloudFiles(_folderId?: string, query?: string): Promise<CloudFileEntry[]> {
    if (!query?.trim()) {
      return [...this.cloudFiles];
    }
    const q = query.trim().toLowerCase();
    return this.cloudFiles.filter((entry) => entry.name.toLowerCase().includes(q));
  }
}
