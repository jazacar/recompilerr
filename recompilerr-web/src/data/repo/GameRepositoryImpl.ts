import { AppLogger } from '../../util/AppLogger';
import type { CloudExport } from '../model/CloudExport';
import type { CloudExportResult } from '../model/CloudExportResult';
import type { CloudImport } from '../model/CloudImport';
import type { CloudImportRomRequest } from '../model/CloudImportRomRequest';
import type { ConsoleDetection } from '../model/ConsoleDetection';
import type { ConsoleInfo } from '../model/ConsoleInfo';
import type { DetectConsoleRequest } from '../model/DetectConsoleRequest';
import type { BuildLogInfo } from '../model/BuildLogInfo';
import type { Game } from '../model/Game';
import type { GameQueryParams } from '../model/GameQueryParams';
import type { NewGame } from '../model/NewGame';
import type { RecompileRequest } from '../model/RecompileRequest';
import type { ServerEvent } from '../model/ServerEvent';
import type { UpdateGameRequest } from '../model/UpdateGameRequest';
import type { UploadSession } from '../model/UploadSession';
import type { UploadSessionInitRequest } from '../model/UploadSessionInitRequest';
import type { ApiClient } from '../remote/ApiClient';
import type { EventStreamClient } from '../remote/EventStreamClient';
import type { RequestOptions } from '../remote/RequestOptions';
import type { GameRepository } from './GameRepository';

const TAG = 'GameRepositoryImpl';

export class GameRepositoryImpl implements GameRepository {
  private readonly apiClient: ApiClient;
  private readonly eventStreamClient: EventStreamClient;

  constructor(apiClient: ApiClient, eventStreamClient: EventStreamClient) {
    this.apiClient = apiClient;
    this.eventStreamClient = eventStreamClient;
  }

  async listConsoles(options?: RequestOptions): Promise<ConsoleInfo[]> {
    AppLogger.debug(TAG, 'listConsoles - loading consoles');
    return this.apiClient.requestJson<ConsoleInfo[]>('/api/v1/consoles', options);
  }

  async detectConsole(req: DetectConsoleRequest, signal?: AbortSignal): Promise<ConsoleDetection> {
    AppLogger.debug(TAG, `detectConsole - names=${req.entry_names?.length ?? 0}`);
    return this.apiClient.requestJson<ConsoleDetection>('/api/v1/consoles/detect', {
      method: 'POST',
      body: req,
      signal,
    });
  }

  async uploadConsoleKeys(consoleId: string, file: File): Promise<ConsoleInfo> {
    AppLogger.debug(TAG, `uploadConsoleKeys - consoleId=${consoleId} file=${file.name}`);
    const formData = new FormData();
    formData.append('file', file);
    return this.apiClient.requestFormData<ConsoleInfo>(
      `/api/v1/consoles/${encodeURIComponent(consoleId)}/keys`,
      formData,
    );
  }

  async uploadConsoleFirmware(
    consoleId: string,
    file: File,
    onProgress: (percent: number) => void,
  ): Promise<ConsoleInfo> {
    AppLogger.debug(TAG, `uploadConsoleFirmware - consoleId=${consoleId} bytes=${file.size}`);
    const formData = new FormData();
    formData.append('file', file);
    return this.apiClient.uploadFormData<ConsoleInfo>(
      `/api/v1/consoles/${encodeURIComponent(consoleId)}/firmware`,
      formData,
      (sent, total) => onProgress(total > 0 ? Math.floor((sent * 100) / total) : 0),
    );
  }

  async deleteConsoleFirmware(consoleId: string): Promise<ConsoleInfo> {
    AppLogger.debug(TAG, `deleteConsoleFirmware - consoleId=${consoleId}`);
    return this.apiClient.requestJson<ConsoleInfo>(
      `/api/v1/consoles/${encodeURIComponent(consoleId)}/firmware`,
      { method: 'DELETE' },
    );
  }

  async listGames(params?: GameQueryParams, options?: RequestOptions): Promise<Game[]> {
    const query = new URLSearchParams();
    if (params?.console) query.set('console', params.console);
    if (params?.status) query.set('status', params.status);
    if (params?.q) query.set('q', params.q);
    if (params?.sort) query.set('sort', params.sort);
    const qs = query.toString();
    const path = qs ? `/api/v1/games?${qs}` : '/api/v1/games';
    AppLogger.debug(TAG, `listGames - path=${path}`);
    return this.apiClient.requestJson<Game[]>(path, options);
  }

  async getGame(id: string, options?: RequestOptions): Promise<Game> {
    AppLogger.debug(TAG, `getGame - id=${id}`);
    return this.apiClient.requestJson<Game>(
      `/api/v1/games/${encodeURIComponent(id)}`,
      options,
    );
  }

  async updateGame(id: string, req: UpdateGameRequest): Promise<Game> {
    AppLogger.debug(TAG, `updateGame - id=${id}`);
    return this.apiClient.requestJson<Game>(`/api/v1/games/${encodeURIComponent(id)}`, {
      method: 'PATCH',
      body: req,
    });
  }

  async uploadGameCover(id: string, file: File): Promise<Game> {
    AppLogger.debug(TAG, `uploadGameCover - id=${id} file=${file.name}`);
    const formData = new FormData();
    formData.append('file', file);
    return this.apiClient.requestFormData<Game>(
      `/api/v1/games/${encodeURIComponent(id)}/cover`,
      formData,
    );
  }

  async fetchOnlineCover(id: string): Promise<Game> {
    AppLogger.debug(TAG, `fetchOnlineCover - id=${id}`);
    return this.apiClient.requestJson<Game>(
      `/api/v1/games/${encodeURIComponent(id)}/cover/fetch`,
      { method: 'POST' },
    );
  }

  async deleteGame(id: string): Promise<void> {
    AppLogger.debug(TAG, `deleteGame - id=${id}`);
    await this.apiClient.requestJson<{ deleted: boolean }>(
      `/api/v1/games/${encodeURIComponent(id)}`,
      { method: 'DELETE' },
    );
  }

  async searchGame(id: string): Promise<Game> {
    AppLogger.debug(TAG, `searchGame - id=${id}`);
    return this.apiClient.requestJson<Game>(`/api/v1/games/${encodeURIComponent(id)}/search`, {
      method: 'POST',
    });
  }

  async refreshGameProjects(id: string): Promise<Game> {
    AppLogger.debug(TAG, `refreshGameProjects - id=${id}`);
    return this.apiClient.requestJson<Game>(
      `/api/v1/games/${encodeURIComponent(id)}/projects/refresh`,
      { method: 'POST' },
    );
  }

  async recompileGame(id: string, request: RecompileRequest = {}): Promise<Game> {
    AppLogger.debug(TAG, `recompileGame - id=${id}`);
    return this.apiClient.requestJson<Game>(`/api/v1/games/${encodeURIComponent(id)}/recompile`, {
      method: 'POST',
      body: request,
    });
  }

  async cancelBuild(id: string): Promise<Game> {
    AppLogger.debug(TAG, `cancelBuild - id=${id}`);
    return this.apiClient.requestJson<Game>(`/api/v1/games/${encodeURIComponent(id)}/cancel`, {
      method: 'POST',
    });
  }

  async retryPendingUploads(id: string): Promise<Game> {
    AppLogger.debug(TAG, `retryPendingUploads - id=${id}`);
    return this.apiClient.requestJson<Game>(
      `/api/v1/games/${encodeURIComponent(id)}/pending-uploads/retry`,
      { method: 'POST' },
    );
  }

  async deletePendingUpload(id: string, uploadId: string): Promise<Game> {
    AppLogger.debug(TAG, `deletePendingUpload - id=${id} uploadId=${uploadId}`);
    return this.apiClient.requestJson<Game>(
      `/api/v1/games/${encodeURIComponent(id)}/pending-uploads/${encodeURIComponent(uploadId)}`,
      { method: 'DELETE' },
    );
  }

  async deleteBuild(id: string, buildId: string): Promise<Game> {
    AppLogger.debug(TAG, `deleteBuild - id=${id} buildId=${buildId}`);
    return this.apiClient.requestJson<Game>(
      `/api/v1/games/${encodeURIComponent(id)}/builds/${encodeURIComponent(buildId)}`,
      { method: 'DELETE' },
    );
  }

  async getBuildLogs(id: string): Promise<BuildLogInfo[]> {
    AppLogger.debug(TAG, `getBuildLogs - id=${id}`);
    return this.apiClient.requestJson<BuildLogInfo[]>(
      `/api/v1/games/${encodeURIComponent(id)}/build-logs`,
    );
  }

  async createBuildLogUrl(gameId: string, logId: string): Promise<string> {
    AppLogger.debug(TAG, `createBuildLogUrl - gameId=${gameId} logId=${logId}`);
    return this.apiClient.createDownloadUrl(
      `/api/v1/games/${encodeURIComponent(gameId)}/build-logs/${encodeURIComponent(logId)}`,
    );
  }

  async createDownloadUrl(
    gameId: string,
    os = 'windows',
    artifactId?: string,
    gpu?: string,
  ): Promise<string> {
    AppLogger.debug(TAG, `createDownloadUrl - gameId=${gameId} os=${os} gpu=${gpu ?? 'any'}`);
    const params = new URLSearchParams({ os });
    if (artifactId) params.set('artifact_id', artifactId);
    if (gpu) params.set('gpu', gpu);
    return this.apiClient.createDownloadUrl(
      `/api/v1/games/${encodeURIComponent(gameId)}/download?${params.toString()}`,
    );
  }

  async createUploadSession(req: UploadSessionInitRequest): Promise<UploadSession> {
    AppLogger.debug(TAG, `createUploadSession - file=${req.file_name} bytes=${req.total_bytes}`);
    return this.apiClient.requestJson<UploadSession>('/api/v1/uploads', {
      method: 'POST',
      body: req,
    });
  }

  async uploadChunk(
    uploadId: string,
    offset: number,
    chunk: Blob,
    signal?: AbortSignal,
  ): Promise<UploadSession> {
    AppLogger.trace(TAG, `uploadChunk - id=${uploadId} offset=${offset} size=${chunk.size}`);
    return this.apiClient.requestBinary<UploadSession>(
      `/api/v1/uploads/${encodeURIComponent(uploadId)}`,
      chunk,
      { 'X-Chunk-Offset': String(offset) },
      { method: 'PATCH', signal },
    );
  }

  async completeUpload(uploadId: string): Promise<NewGame> {
    AppLogger.debug(TAG, `completeUpload - id=${uploadId}`);
    return this.apiClient.requestJson<NewGame>(
      `/api/v1/uploads/${encodeURIComponent(uploadId)}/complete`,
      // The upload widget shows this step
      { method: 'POST', background: true },
    );
  }

  async cancelUpload(uploadId: string): Promise<void> {
    AppLogger.debug(TAG, `cancelUpload - id=${uploadId}`);
    await this.apiClient.requestJson<{ canceled: boolean }>(
      `/api/v1/uploads/${encodeURIComponent(uploadId)}`,
      { method: 'DELETE' },
    );
  }

  async importRomFromCloud(req: CloudImportRomRequest): Promise<NewGame | CloudImport> {
    AppLogger.debug(TAG, `importRomFromCloud - fileId=${req.file_id} name=${req.file_name}`);
    return this.apiClient.requestJson<NewGame | CloudImport>('/api/v1/cloud/import-rom', {
      method: 'POST',
      body: req,
    });
  }

  async listCloudImports(options?: RequestOptions): Promise<CloudImport[]> {
    return this.apiClient.requestJson<CloudImport[]>('/api/v1/cloud/imports', options);
  }

  async exportBuildToCloud(
    gameId: string,
    os = 'windows',
    artifactId?: string,
    background = false,
    gpu?: string,
  ): Promise<CloudExportResult | CloudExport> {
    AppLogger.debug(TAG, `exportBuildToCloud - gameId=${gameId} os=${os} gpu=${gpu ?? 'any'}`);
    const body: Record<string, string | boolean> = { os };
    if (artifactId) body.artifact_id = artifactId;
    if (gpu) body.gpu = gpu;
    if (background) body.background = true;
    return this.apiClient.requestJson<CloudExportResult | CloudExport>(
      `/api/v1/games/${encodeURIComponent(gameId)}/export-cloud`,
      { method: 'POST', body },
    );
  }

  async listCloudExports(options?: RequestOptions): Promise<CloudExport[]> {
    return this.apiClient.requestJson<CloudExport[]>('/api/v1/cloud/exports', options);
  }

  subscribeEvents(onEvent: (event: ServerEvent) => void): () => void {
    return this.eventStreamClient.subscribe(onEvent);
  }
}
