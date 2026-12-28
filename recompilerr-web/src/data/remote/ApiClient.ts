import { AppLogger } from '../../util/AppLogger';
import { ApiError } from './ApiError';
import { HttpError } from './HttpError';
import { NetworkError } from './NetworkError';
import { RequestActivity } from './RequestActivity';
import type { RequestOptions } from './RequestOptions';
import type { TokenStore } from './TokenStore';

const TAG = 'ApiClient';

export class ApiClient {
  readonly activity = new RequestActivity();
  private readonly baseUrl: string;
  private readonly tokenStore: TokenStore;
  private unauthorizedListeners = new Set<() => void>();

  constructor(tokenStore: TokenStore, baseUrl?: string) {
    this.tokenStore = tokenStore;
    const configured = baseUrl ?? (import.meta.env.VITE_API_BASE_URL || '');
    this.baseUrl = configured.replace(/\/+$/, '');
  }

  getBaseUrl(): string {
    return this.baseUrl;
  }

  getToken(): string | null {
    return this.tokenStore.getToken();
  }

  setToken(token: string, remember = true): void {
    this.tokenStore.setToken(token, remember);
  }

  clearToken(): void {
    this.tokenStore.clear();
  }

  onUnauthorized(listener: () => void): () => void {
    this.unauthorizedListeners.add(listener);
    return () => {
      this.unauthorizedListeners.delete(listener);
    };
  }

  buildUrl(path: string): string {
    return `${this.baseUrl}${path}`;
  }

  buildDownloadUrl(gameId: string, os = 'windows', artifactId?: string): string {
    const token = this.tokenStore.getToken() || '';
    const params = new URLSearchParams({ os, token });
    if (artifactId) {
      params.set('artifact_id', artifactId);
    }
    return `${this.baseUrl}/api/v1/games/${encodeURIComponent(gameId)}/download?${params.toString()}`;
  }

  buildLogUrl(gameId: string, logId: string): string {
    const params = new URLSearchParams({ token: this.tokenStore.getToken() || '' });
    return `${this.baseUrl}/api/v1/games/${encodeURIComponent(gameId)}/build-logs/${encodeURIComponent(logId)}?${params.toString()}`;
  }

  async requestJson<T>(
    path: string,
    options?: RequestOptions & {
      method?: string;
      body?: unknown;
      signal?: AbortSignal;
      skipAuthRedirect?: boolean;
    },
  ): Promise<T> {
    const method = options?.method ?? 'GET';
    const headers: Record<string, string> = {
      Accept: 'application/json',
    };
    const token = this.tokenStore.getToken();
    if (token) {
      headers.Authorization = `Bearer ${token}`;
    }
    let payload: string | undefined;
    if (options?.body !== undefined) {
      headers['Content-Type'] = 'application/json';
      payload = JSON.stringify(options.body);
    }

    AppLogger.trace(TAG, `requestJson - ${method} ${path}`);
    return this.send<T>(
      path,
      { method, headers, body: payload, signal: options?.signal },
      options,
    );
  }

  async requestFormData<T>(
    path: string,
    formData: FormData,
    options?: { method?: string; signal?: AbortSignal },
  ): Promise<T> {
    const method = options?.method ?? 'POST';
    const headers: Record<string, string> = {
      Accept: 'application/json',
    };
    const token = this.tokenStore.getToken();
    if (token) {
      headers.Authorization = `Bearer ${token}`;
    }

    AppLogger.trace(TAG, `requestFormData - ${method} ${path}`);
    return this.send<T>(path, { method, headers, body: formData, signal: options?.signal });
  }

  async requestBinary<T>(
    path: string,
    chunk: Blob,
    extraHeaders: Record<string, string>,
    options?: { method?: string; signal?: AbortSignal },
  ): Promise<T> {
    const method = options?.method ?? 'PATCH';
    const headers: Record<string, string> = {
      Accept: 'application/json',
      'Content-Type': 'application/octet-stream',
      ...extraHeaders,
    };
    const token = this.tokenStore.getToken();
    if (token) {
      headers.Authorization = `Bearer ${token}`;
    }

    AppLogger.trace(TAG, `requestBinary - ${method} ${path} bytes=${chunk.size}`);
    // The chunks of an upload, which shows its own progress
    return this.send<T>(
      path,
      { method, headers, body: chunk, signal: options?.signal },
      { background: true },
    );
  }

  /** Body of an endless `text/event-stream` answer, which ends when `signal` is aborted. */
  async openEventStream(
    path: string,
    options: { signal: AbortSignal; lastEventId?: string },
  ): Promise<ReadableStream<Uint8Array>> {
    const headers: Record<string, string> = { Accept: 'text/event-stream' };
    const token = this.tokenStore.getToken();
    if (token) {
      headers.Authorization = `Bearer ${token}`;
    }
    if (options.lastEventId) {
      headers['Last-Event-ID'] = options.lastEventId;
    }

    AppLogger.trace(TAG, `openEventStream - ${path}`);
    const response = await this.fetchResponse(path, {
      headers,
      cache: 'no-store',
      signal: options.signal,
    });
    const contentType = response.headers.get('content-type') || '';
    if (!response.ok) {
      await this.parseResponse(response);
    }
    if (!response.body || !contentType.includes('text/event-stream')) {
      // A page of a proxy
      void response.body?.cancel();
      throw new HttpError(response.status);
    }
    return response.body;
  }

  private async send<T>(
    path: string,
    init: RequestInit,
    options?: RequestOptions & { skipAuthRedirect?: boolean },
  ): Promise<T> {
    const endActivity = options?.background ? undefined : this.activity.begin();
    try {
      const response = await this.fetchResponse(path, init);
      return await this.parseResponse<T>(response, options?.skipAuthRedirect);
    } finally {
      endActivity?.();
    }
  }

  private async fetchResponse(path: string, init: RequestInit): Promise<Response> {
    try {
      return await fetch(this.buildUrl(path), init);
    } catch (err) {
      if (init.signal?.aborted) throw err;
      throw new NetworkError(err);
    }
  }

  private async parseResponse<T>(response: Response, skipAuthRedirect = false): Promise<T> {
    const contentType = response.headers.get('content-type') || '';
    const isJson = contentType.includes('application/json');

    if (!response.ok) {
      const error = await this.readError(response, isJson);
      // A wrong current password is a 401 too, but the session is still valid
      const isSessionOver = response.status === 401 && error.code !== 'current_password_incorrect';
      if (isSessionOver && !skipAuthRedirect && this.tokenStore.getToken()) {
        AppLogger.warn(TAG, 'parseResponse - received 401 unauthorized, clearing session');
        this.tokenStore.clear();
        this.unauthorizedListeners.forEach((fn) => fn());
      }
      throw error;
    }

    if (response.status === 204 || !isJson) {
      return undefined as T;
    }

    return (await response.json()) as T;
  }

  private async readError(response: Response, isJson: boolean): Promise<ApiError> {
    const { status } = response;
    // Only the form in seconds, which is the one that the server sends
    const seconds = Number.parseInt(response.headers.get('retry-after') ?? '', 10);
    const retryAfter = Number.isNaN(seconds) ? undefined : seconds;
    if (isJson) {
      try {
        const data = (await response.json()) as {
          error?: string;
          code?: string;
          params?: Record<string, string | number>;
        };
        if (data.error) return new ApiError(status, data.error, data.code, retryAfter, data.params);
      } catch {
        // Not the JSON of the API
      }
    }
    return new HttpError(status, retryAfter);
  }
}
