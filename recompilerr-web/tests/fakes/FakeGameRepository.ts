import type { CloudExport } from '../../src/data/model/CloudExport';
import type { CloudExportResult } from '../../src/data/model/CloudExportResult';
import type { CloudImport } from '../../src/data/model/CloudImport';
import type { CloudImportRomRequest } from '../../src/data/model/CloudImportRomRequest';
import type { ConsoleDetection } from '../../src/data/model/ConsoleDetection';
import type { ConsoleInfo } from '../../src/data/model/ConsoleInfo';
import type { DetectConsoleRequest } from '../../src/data/model/DetectConsoleRequest';
import type { BuildLogInfo } from '../../src/data/model/BuildLogInfo';
import type { FirmwareKeysCheck } from '../../src/data/model/FirmwareKeysCheck';
import type { Game } from '../../src/data/model/Game';
import type { GameQueryParams } from '../../src/data/model/GameQueryParams';
import type { NewGame } from '../../src/data/model/NewGame';
import type { PendingUpload } from '../../src/data/model/PendingUpload';
import type { RecompileRequest } from '../../src/data/model/RecompileRequest';
import type { ServerEvent } from '../../src/data/model/ServerEvent';
import type { UpdateGameRequest } from '../../src/data/model/UpdateGameRequest';
import type { UploadSession } from '../../src/data/model/UploadSession';
import type { UploadSessionInitRequest } from '../../src/data/model/UploadSessionInitRequest';
import { ApiError } from '../../src/data/remote/ApiError';
import type { RequestOptions } from '../../src/data/remote/RequestOptions';
import type { GameRepository } from '../../src/data/repo/GameRepository';

export class FakeGameRepository implements GameRepository {
  consoles: ConsoleInfo[];
  games: Game[];
  buildLogs: BuildLogInfo[] = [];
  exportedCloudCalls: {
    gameId: string;
    os: string;
    artifactId?: string;
    background: boolean;
    gpu?: string;
  }[] = [];
  importedCloudRequests: CloudImportRomRequest[] = [];
  /** Error of the next imports from the cloud. */
  importError: Error | null = null;
  /** What a WebDAV storage does with an import in the background. */
  importsInBackground = false;
  cloudImports: CloudImport[] = [];
  /** What is different in the answer to the next imports, which can have ended already. */
  importAnswer: Partial<CloudImport> = {};
  listImportsCalls = 0;
  /** What a WebDAV storage does with an export in the background. */
  exportsInBackground = false;
  cloudExports: CloudExport[] = [];
  listExportsCalls = 0;
  /** Error of the next exports. */
  exportError: Error | null = null;
  private exportCount = 0;
  /** Error of the next download links. */
  downloadError: Error | null = null;
  /** Error of the next deletions of a build. */
  deleteBuildError: Error | null = null;
  /** The next deletions of a build wait for it. */
  deleteBuildGate: Promise<void> | null = null;
  deletedBuilds: string[] = [];
  recompileCalls: ({ id: string } & RecompileRequest)[] = [];
  refreshProjectCalls: string[] = [];
  updateRequests: UpdateGameRequest[] = [];
  searchCalls: string[] = [];
  /** False like a server that does not know `console_id`. */
  changesConsoles = true;
  detectRequests: DetectConsoleRequest[] = [];
  /** What the server finds in each file. */
  detection: Partial<ConsoleDetection> = { console_id: 'switch', confidence: 'likely' };
  /** Error of the next detections. */
  detectError: Error | null = null;
  /** The next detections wait for it. */
  detectGate: Promise<void> | null = null;
  /** Warning in the answer about the next new games. */
  consoleWarning: string | null = null;
  uploadRequests: UploadSessionInitRequest[] = [];
  /** Error of the next completions of an upload. */
  completeError: Error | null = null;
  /** The next firmware uploads wait for it. */
  firmwareGate: Promise<void> | null = null;
  /** Error of the next firmware uploads. */
  firmwareError: Error | null = null;
  /** Tells the last firmware upload how much was sent. */
  firmwareProgress: (percent: number) => void = () => {};
  /** What the server says after the next uploads of keys or firmware. An older one does not say it. */
  firmwareKeys: FirmwareKeysCheck | undefined;
  canceledUploads: string[] = [];
  /** Error of the next cancellations of an upload. */
  cancelError: Error | null = null;
  /** The next cancellations wait for it. */
  cancelGate: Promise<void> | null = null;
  /** Options of each request of the list of games. */
  listOptions: (RequestOptions | undefined)[] = [];
  private listeners = new Set<(event: ServerEvent) => void>();
  private uploads = new Map<string, UploadSession>();

  constructor(options?: { consoles?: ConsoleInfo[]; games?: Game[] }) {
    this.consoles = options?.consoles ?? [
      {
        id: 'switch',
        name: 'Nintendo Switch',
        short_name: 'Switch',
        enabled: true,
        future: false,
        aux_status: 'configured',
        aux_file_summary: 'prod.keys (v19.0.1)',
        firmware_status: 'missing',
        firmware_summary: null,
        game_count: 2,
      },
      {
        id: 'switch2',
        name: 'Nintendo Switch 2',
        short_name: 'Switch 2',
        enabled: true,
        future: false,
        aux_status: 'missing',
        aux_file_summary: 'switch2.keys / prod.keys not uploaded',
        firmware_status: 'missing',
        firmware_summary: null,
        game_count: 0,
      },
      {
        id: 'n64',
        name: 'Nintendo 64',
        short_name: 'N64',
        enabled: false,
        future: true,
        aux_status: 'pending',
        aux_file_summary: 'N64Recomp runtime',
        firmware_status: 'pending',
        firmware_summary: null,
        game_count: 0,
      },
    ];
    this.games = options?.games ?? [];
  }

  async listConsoles(): Promise<ConsoleInfo[]> {
    return this.consoles.map((c) => ({
      ...c,
      game_count: this.games.filter((g) => g.console_id === c.id).length,
    }));
  }

  async detectConsole(req: DetectConsoleRequest): Promise<ConsoleDetection> {
    this.detectRequests.push(req);
    const { detection } = this;
    await this.detectGate;
    if (this.detectError) throw this.detectError;
    return {
      console_id: null,
      confidence: 'none',
      signals: [],
      alternatives: [],
      unsupported_format: null,
      has_game: true,
      ...detection,
    };
  }

  async uploadConsoleKeys(consoleId: string, file: File): Promise<ConsoleInfo> {
    const target = this.consoles.find((c) => c.id === consoleId);
    if (!target) throw new ApiError(404, 'Console not found');
    target.aux_status = 'configured';
    target.aux_file_summary = file.name;
    target.firmware_keys = this.firmwareKeys;
    return { ...target };
  }

  async uploadConsoleFirmware(
    consoleId: string,
    file: File,
    onProgress: (percent: number) => void,
  ): Promise<ConsoleInfo> {
    const target = this.consoles.find((c) => c.id === consoleId);
    if (!target) throw new ApiError(404, 'Console not found');
    this.firmwareProgress = onProgress;
    await this.firmwareGate;
    if (this.firmwareError) throw this.firmwareError;
    target.firmware_status = 'configured';
    target.firmware_summary = {
      file_count: 2,
      size_bytes: file.size,
      uploaded_at: '2026-01-15T12:00:00Z',
    };
    target.firmware_keys = this.firmwareKeys;
    return { ...target };
  }

  async deleteConsoleFirmware(consoleId: string): Promise<ConsoleInfo> {
    const target = this.consoles.find((c) => c.id === consoleId);
    if (!target) throw new ApiError(404, 'Console not found');
    target.firmware_status = 'missing';
    target.firmware_summary = null;
    target.firmware_keys = undefined;
    return { ...target };
  }

  async listGames(_params?: GameQueryParams, options?: RequestOptions): Promise<Game[]> {
    this.listOptions.push(options);
    return [...this.games];
  }

  async getGame(id: string): Promise<Game> {
    const found = this.games.find((g) => g.id === id);
    if (!found) throw new ApiError(404, 'Game not found');
    return { ...found };
  }

  async updateGame(id: string, req: UpdateGameRequest): Promise<Game> {
    this.updateRequests.push(req);
    const idx = this.games.findIndex((g) => g.id === id);
    if (idx < 0) throw new ApiError(404, 'Game not found');
    const updated: Game = {
      ...this.games[idx],
      title: req.title ?? this.games[idx].title,
      cover_url: req.clear_cover ? null : this.games[idx].cover_url,
      console_id: (this.changesConsoles && req.console_id) || this.games[idx].console_id,
    };
    this.games[idx] = updated;
    return { ...updated };
  }

  async uploadGameCover(id: string, file: File): Promise<Game> {
    const idx = this.games.findIndex((g) => g.id === id);
    if (idx < 0) throw new ApiError(404, 'Game not found');
    const updated: Game = {
      ...this.games[idx],
      cover_url: `/api/v1/games/${id}/cover/${file.name}`,
    };
    this.games[idx] = updated;
    return { ...updated };
  }

  async fetchOnlineCover(id: string): Promise<Game> {
    const idx = this.games.findIndex((g) => g.id === id);
    if (idx < 0) throw new ApiError(404, 'Game not found');
    const updated: Game = {
      ...this.games[idx],
      cover_url: `/api/v1/games/${id}/cover?v=online`,
    };
    this.games[idx] = updated;
    return { ...updated };
  }

  async deleteGame(id: string): Promise<void> {
    this.games = this.games.filter((g) => g.id !== id);
  }

  async searchGame(id: string): Promise<Game> {
    this.searchCalls.push(id);
    const idx = this.games.findIndex((g) => g.id === id);
    if (idx < 0) throw new ApiError(404, 'Game not found');
    this.games[idx] = { ...this.games[idx], status: 'searching', phase_index: 1 };
    return { ...this.games[idx] };
  }

  async refreshGameProjects(id: string): Promise<Game> {
    this.refreshProjectCalls.push(id);
    const idx = this.games.findIndex((g) => g.id === id);
    if (idx < 0) throw new ApiError(404, 'Game not found');
    return { ...this.games[idx] };
  }

  async recompileGame(id: string, request: RecompileRequest = {}): Promise<Game> {
    this.recompileCalls.push({ id, ...request });
    const idx = this.games.findIndex((g) => g.id === id);
    if (idx < 0) throw new ApiError(404, 'Game not found');
    this.games[idx] = {
      ...this.games[idx],
      status: 'recompiling',
      progress: 20,
      phase_index: 3,
    };
    return { ...this.games[idx] };
  }

  private withPendingUploads(id: string, uploads: PendingUpload[]): Game {
    const game = this.games.find((g) => g.id === id);
    if (!game?.pending_uploads?.length) {
      throw new ApiError(404, 'No upload waits', 'pending_upload_not_found');
    }
    const updated: Game = {
      ...game,
      pending_uploads: uploads,
      status: uploads.length > 0 || game.has_build ? game.status : 'uncompiled',
    };
    this.games = this.games.map((g) => (g.id === id ? updated : g));
    return updated;
  }

  async retryPendingUploads(id: string): Promise<Game> {
    const uploads = this.games.find((g) => g.id === id)?.pending_uploads ?? [];
    const next_attempt_at = new Date().toISOString();
    return this.withPendingUploads(id, uploads.map((one) => ({ ...one, next_attempt_at })));
  }

  async deletePendingUpload(id: string, uploadId: string): Promise<Game> {
    const uploads = this.games.find((g) => g.id === id)?.pending_uploads ?? [];
    return this.withPendingUploads(id, uploads.filter((one) => one.id !== uploadId));
  }

  async deleteBuild(id: string, buildId: string): Promise<Game> {
    this.deletedBuilds.push(buildId);
    await this.deleteBuildGate;
    if (this.deleteBuildError) throw this.deleteBuildError;
    const game = this.games.find((g) => g.id === id);
    const deleted = game?.builds?.find((build) => build.id === buildId);
    if (!game || !deleted) throw new ApiError(404, 'No such build', 'build_not_found');
    const builds = (game.builds ?? []).filter((build) => build !== deleted);
    const updated: Game = {
      ...game,
      builds,
      has_build: builds.length > 0,
      status: builds.length > 0 ? game.status : 'uncompiled',
      os_ready: {
        ...game.os_ready,
        [deleted.target_os]: builds.some((build) => build.target_os === deleted.target_os),
      },
    };
    this.games = this.games.map((g) => (g.id === id ? updated : g));
    return updated;
  }

  async cancelBuild(id: string): Promise<Game> {
    const idx = this.games.findIndex((g) => g.id === id);
    if (idx < 0) throw new ApiError(404, 'Game not found');
    const { has_build } = this.games[idx];
    this.games[idx] = {
      ...this.games[idx],
      status: has_build ? 'ready' : 'uncompiled',
      progress: has_build ? 100 : 0,
      stalled_since: null,
    };
    return { ...this.games[idx] };
  }

  async getBuildLogs(): Promise<BuildLogInfo[]> {
    return [...this.buildLogs];
  }

  async createBuildLogUrl(gameId: string, logId: string): Promise<string> {
    if (this.downloadError) throw this.downloadError;
    return `/api/v1/games/${gameId}/build-logs/${logId}`;
  }

  async createDownloadUrl(
    gameId: string,
    os = 'windows',
    artifactId?: string,
    gpu?: string,
  ): Promise<string> {
    if (this.downloadError) throw this.downloadError;
    const params = new URLSearchParams({ os });
    if (artifactId) params.set('artifact_id', artifactId);
    if (gpu) params.set('gpu', gpu);
    return `/api/v1/games/${gameId}/download?${params.toString()}`;
  }

  async createUploadSession(req: UploadSessionInitRequest): Promise<UploadSession> {
    this.uploadRequests.push(req);
    const session: UploadSession = {
      id: `up-${Date.now()}`,
      file_name: req.file_name,
      total_bytes: req.total_bytes,
      uploaded_bytes: 0,
      chunk_size: 1024 * 1024,
      console_id: req.console_id,
      game_name: req.game_name,
      auto_recompile: req.auto_recompile,
      status: 'uploading',
    };
    this.uploads.set(session.id, session);
    return { ...session };
  }

  async uploadChunk(uploadId: string, offset: number, chunk: Blob): Promise<UploadSession> {
    const session = this.uploads.get(uploadId);
    if (!session) throw new ApiError(404, 'Upload not found');
    session.uploaded_bytes = Math.min(session.total_bytes, offset + chunk.size);
    return { ...session };
  }

  async completeUpload(uploadId: string): Promise<NewGame> {
    if (this.completeError) throw this.completeError;
    const session = this.uploads.get(uploadId);
    if (!session) throw new ApiError(404, 'Upload not found');
    const game: Game = {
      id: `game-${Date.now()}`,
      console_id: session.console_id,
      title: session.game_name || session.file_name,
      title_id: '0100000000000001',
      status: session.auto_recompile ? 'searching' : 'uncompiled',
      progress: 0,
      phase_index: session.auto_recompile ? 1 : 0,
      updated_at: '2026-12-21T12:00:00Z',
      has_build: false,
      os_ready: { windows: false, linux: false, macos: false },
      builds: [],
      logs: [],
    };
    this.games = [game, ...this.games];
    this.uploads.delete(uploadId);
    return { ...game, console_warning: this.consoleWarning };
  }

  async cancelUpload(uploadId: string): Promise<void> {
    this.canceledUploads.push(uploadId);
    await this.cancelGate;
    if (this.cancelError) throw this.cancelError;
    this.uploads.delete(uploadId);
  }

  async listCloudImports(): Promise<CloudImport[]> {
    this.listImportsCalls += 1;
    return this.cloudImports.map((item) => ({ ...item }));
  }

  async importRomFromCloud(req: CloudImportRomRequest): Promise<NewGame | CloudImport> {
    if (this.importError) throw this.importError;
    this.importedCloudRequests.push(req);
    const console_id = req.console_id === 'auto' ? this.detection.console_id : req.console_id;
    if (this.importsInBackground && req.background) {
      const started: CloudImport = {
        id: `import-${this.cloudImports.length + 1}`,
        file_id: req.file_id,
        file_name: req.file_name,
        status: 'running',
        step: 'inspecting',
        cleanup_pending: false,
        started_at: new Date().toISOString(),
        ...this.importAnswer,
      };
      // The server only knows it after it looks inside the file
      const failure: Partial<CloudImport> = console_id
        ? {}
        : { status: 'failed', error: { error: 'Unknown console', code: 'console_undetermined' } };
      this.cloudImports = [{ ...started, ...failure }, ...this.cloudImports];
      return { ...started };
    }
    if (!console_id) throw new ApiError(409, 'Unknown console', 'console_undetermined');
    const game: Game = {
      id: `cloud-game-${Date.now()}`,
      console_id,
      title: req.game_name || req.file_name.replace(/\.zip$/i, ''),
      title_id: '0100000000000099',
      status: req.auto_recompile ? 'searching' : 'uncompiled',
      progress: 0,
      phase_index: req.auto_recompile ? 1 : 0,
      updated_at: '2026-12-23T12:00:00Z',
      has_build: false,
      os_ready: { windows: false, linux: false, macos: false },
      builds: [],
      logs: [],
    };
    this.games = [game, ...this.games];
    return { ...game, console_warning: this.consoleWarning };
  }

  async listCloudExports(): Promise<CloudExport[]> {
    this.listExportsCalls += 1;
    return this.cloudExports.map((item) => ({ ...item }));
  }

  async exportBuildToCloud(
    gameId: string,
    os = 'windows',
    artifactId?: string,
    background = false,
    gpu?: string,
  ): Promise<CloudExportResult | CloudExport> {
    this.exportedCloudCalls.push({ gameId, os, artifactId, background, ...(gpu ? { gpu } : {}) });
    if (this.exportError) throw this.exportError;
    const file_name = `${gameId}-${os}-portable.zip`;
    if (this.exportsInBackground && background) {
      const artifact_id = artifactId ?? `current-${os}`;
      const running = this.cloudExports.find(
        (item) => item.status === 'running' && item.artifact_id === artifact_id,
      );
      if (running) return { ...running };
      const started: CloudExport = {
        id: `export-${++this.exportCount}`,
        game_id: gameId,
        artifact_id,
        file_name,
        size_bytes: 1_524_713_390,
        status: 'running',
        step: 'inspecting',
        result: null,
        error: null,
        started_at: new Date().toISOString(),
        finished_at: null,
      };
      this.cloudExports = [started, ...this.cloudExports];
      return { ...started };
    }
    return {
      provider_id: 'google_drive',
      file_id: `drive-export-${gameId}`,
      file_name,
      size_bytes: 1_524_713_390,
      encrypted_aes256: true,
      web_view_link: 'https://drive.google.com/file/d/drive-export/view',
    };
  }

  /** The server finishes an export to WebDAV. */
  completeExport(id: string, encrypted_aes256 = false): void {
    this.cloudExports = this.cloudExports.map((item) =>
      item.id === id
        ? {
            ...item,
            status: 'completed',
            finished_at: new Date().toISOString(),
            result: {
              provider_id: 'webdav',
              file_id: `storage-known/downloads/${id}/${item.file_name}`,
              file_name: item.file_name,
              size_bytes: item.size_bytes ?? 0,
              encrypted_aes256,
              web_view_link: null,
            },
          }
        : item,
    );
  }

  subscribeEvents(onEvent: (event: ServerEvent) => void): () => void {
    this.listeners.add(onEvent);
    return () => {
      this.listeners.delete(onEvent);
    };
  }

  emitEvent(event: ServerEvent): void {
    this.listeners.forEach((listener) => listener(event));
  }
}
