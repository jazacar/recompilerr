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
import type { RequestOptions } from '../remote/RequestOptions';

export interface GameRepository {
  /** The console of a .zip, from its name and the names in it. */
  detectConsole(req: DetectConsoleRequest, signal?: AbortSignal): Promise<ConsoleDetection>;
  listConsoles(options?: RequestOptions): Promise<ConsoleInfo[]>;
  uploadConsoleKeys(consoleId: string, file: File): Promise<ConsoleInfo>;
  /** `onProgress` gets how much was sent, from 0 to 100. Then the server checks the archive. */
  uploadConsoleFirmware(
    consoleId: string,
    file: File,
    onProgress: (percent: number) => void,
  ): Promise<ConsoleInfo>;
  deleteConsoleFirmware(consoleId: string): Promise<ConsoleInfo>;
  listGames(params?: GameQueryParams, options?: RequestOptions): Promise<Game[]>;
  getGame(id: string, options?: RequestOptions): Promise<Game>;
  updateGame(id: string, req: UpdateGameRequest): Promise<Game>;
  uploadGameCover(id: string, file: File): Promise<Game>;
  fetchOnlineCover(id: string): Promise<Game>;
  deleteGame(id: string): Promise<void>;
  searchGame(id: string): Promise<Game>;
  refreshGameProjects(id: string): Promise<Game>;
  recompileGame(id: string, request?: RecompileRequest): Promise<Game>;
  cancelBuild(id: string): Promise<Game>;
  /** Uploads now the finished builds that wait for it. */
  retryPendingUploads(id: string): Promise<Game>;
  /** The finished build is lost. */
  deletePendingUpload(id: string, uploadId: string): Promise<Game>;
  /** The game, its ROM and its other builds stay. */
  deleteBuild(id: string, buildId: string): Promise<Game>;
  /** Complete build logs, newest first (administrators only) */
  getBuildLogs(id: string): Promise<BuildLogInfo[]>;
  /** These two return an address that expires soon: open it at once. */
  createBuildLogUrl(gameId: string, logId: string): Promise<string>;
  createDownloadUrl(
    gameId: string,
    os?: string,
    artifactId?: string,
    gpu?: string,
  ): Promise<string>;
  createUploadSession(req: UploadSessionInitRequest): Promise<UploadSession>;
  uploadChunk(
    uploadId: string,
    offset: number,
    chunk: Blob,
    signal?: AbortSignal,
  ): Promise<UploadSession>;
  completeUpload(uploadId: string): Promise<NewGame>;
  cancelUpload(uploadId: string): Promise<void>;
  /** Gives the game, or the import that goes on in the server if the storage is WebDAV. */
  importRomFromCloud(req: CloudImportRomRequest): Promise<NewGame | CloudImport>;
  listCloudImports(options?: RequestOptions): Promise<CloudImport[]>;
  /**
   * Gives the saved file, or the export that goes on in the server if `background` is set and the
   * storage is WebDAV.
   */
  exportBuildToCloud(
    gameId: string,
    os?: string,
    artifactId?: string,
    background?: boolean,
    gpu?: string,
  ): Promise<CloudExportResult | CloudExport>;
  listCloudExports(options?: RequestOptions): Promise<CloudExport[]>;
  subscribeEvents(onEvent: (event: ServerEvent) => void): () => void;
}
