import { AppLogger } from '../../util/AppLogger';
import { ApiError } from './ApiError';
import type { TokenStore } from './TokenStore';

const TAG = 'ApiClient';

export class ApiClient {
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
    options?: {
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
    const response = await fetch(this.buildUrl(path), {
      method,
      headers,
      body: payload,
      signal: options?.signal,
    });
    return this.parseResponse<T>(response, options?.skipAuthRedirect);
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
    const response = await fetch(this.buildUrl(path), {
      method,
      headers,
      body: formData,
      signal: options?.signal,
    });
    return this.parseResponse<T>(response);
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
    const response = await fetch(this.buildUrl(path), {
      method,
      headers,
      body: chunk,
      signal: options?.signal,
    });
    return this.parseResponse<T>(response);
  }

  private async parseResponse<T>(response: Response, skipAuthRedirect = false): Promise<T> {
    if (response.status === 401 && !skipAuthRedirect && this.tokenStore.getToken()) {
      AppLogger.warn(TAG, 'parseResponse - received 401 unauthorized, clearing session');
      this.tokenStore.clear();
      this.unauthorizedListeners.forEach((fn) => fn());
    }

    const contentType = response.headers.get('content-type') || '';
    const isJson = contentType.includes('application/json');

    if (!response.ok) {
      let message = `HTTP ${response.status}`;
      let code: string | undefined;
      if (isJson) {
        try {
          const data = (await response.json()) as {
            error?: string;
            message?: string;
            code?: string;
          };
          message = data.error || data.message || message;
          code = data.code;
        } catch {
          // Ignore JSON parse error on error response
        }
      } else {
        try {
          const text = await response.text();
          if (text.trim()) message = text.trim();
        } catch {
          // Ignore
        }
      }
      // Only the form in seconds, which is the one that the server sends
      const retryAfter = Number.parseInt(response.headers.get('retry-after') ?? '', 10);
      throw new ApiError(
        response.status,
        message,
        code,
        Number.isNaN(retryAfter) ? undefined : retryAfter,
      );
    }

    if (response.status === 204 || !isJson) {
      return undefined as T;
    }

    return (await response.json()) as T;
  }
}
