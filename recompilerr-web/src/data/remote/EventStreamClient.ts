import { AppLogger } from '../../util/AppLogger';
import type { ServerEvent } from '../model/ServerEvent';
import type { ApiClient } from './ApiClient';
import { ApiError } from './ApiError';
import type { SseMessage } from './SseMessage';
import { SseParser } from './SseParser';

const TAG = 'EventStreamClient';

const EVENT_NAMES: ReadonlySet<string> = new Set([
  'game_updated',
  'game_deleted',
  'server_status',
  'build_metrics',
]);

const FIRST_WAIT_MS = 1_000;
const MAX_WAIT_MS = 30_000;
/** The server writes at least every 15 seconds, so this is a connection that no longer works. */
const MAX_SILENCE_MS = 45_000;

/**
 * The live events of the server, in one connection for all the listeners. It connects again for as
 * long as somebody listens and the session is valid, and then sends `reconnected`.
 */
export class EventStreamClient {
  private readonly apiClient: ApiClient;
  private listeners = new Set<(event: ServerEvent) => void>();
  private isActive = false;
  /** The current connection, or null while it waits for the next attempt. */
  private connection: AbortController | null = null;
  private retryTimer: ReturnType<typeof setTimeout> | undefined;
  private silenceTimer: ReturnType<typeof setTimeout> | undefined;
  private lastByteAt = 0;
  private failures = 0;
  private firstWait = FIRST_WAIT_MS;
  private lastEventId = '';
  /** Events may have been lost since the first attempt to connect. */
  private hasGap = false;

  constructor(apiClient: ApiClient) {
    this.apiClient = apiClient;
  }

  subscribe(listener: (event: ServerEvent) => void): () => void {
    this.listeners.add(listener);
    if (!this.isActive) {
      this.connect();
    }
    return () => {
      this.listeners.delete(listener);
      if (this.listeners.size === 0) {
        this.disconnect();
      }
    };
  }

  connect(): void {
    this.disconnect();
    if (!this.apiClient.getToken()) {
      AppLogger.debug(TAG, 'connect - skipped because no auth token present');
      return;
    }
    this.isActive = true;
    this.failures = 0;
    this.firstWait = FIRST_WAIT_MS;
    this.lastEventId = '';
    this.hasGap = false;
    window.addEventListener('online', this.onOnline);
    document.addEventListener('visibilitychange', this.onVisibilityChange);
    void this.open();
  }

  disconnect(): void {
    if (!this.isActive) return;
    AppLogger.debug(TAG, 'disconnect - closing SSE stream');
    this.isActive = false;
    window.removeEventListener('online', this.onOnline);
    document.removeEventListener('visibilitychange', this.onVisibilityChange);
    this.closeConnection();
  }

  // The network may be another one, so a connection from before is not trusted
  private readonly onOnline = (): void => this.reconnectNow();

  private readonly onVisibilityChange = (): void => {
    if (document.visibilityState !== 'visible') return;
    // The timers stop while the device sleeps
    const isSilent = Date.now() - this.lastByteAt >= MAX_SILENCE_MS;
    if (!this.connection || isSilent) this.reconnectNow();
  };

  private reconnectNow(): void {
    this.failures = 0;
    this.hasGap = true;
    void this.open();
  }

  private closeConnection(): void {
    clearTimeout(this.retryTimer);
    clearTimeout(this.silenceTimer);
    this.connection?.abort();
    this.connection = null;
  }

  private async open(): Promise<void> {
    this.closeConnection();
    const connection = new AbortController();
    this.connection = connection;
    this.watchSilence(connection);
    AppLogger.debug(TAG, 'open - opening SSE stream');
    let openedAt: number | null = null;
    try {
      const body = await this.apiClient.openEventStream('/api/v1/events', {
        signal: connection.signal,
        lastEventId: this.lastEventId,
      });
      if (this.connection !== connection) return;
      openedAt = Date.now();
      this.watchSilence(connection);
      if (this.hasGap) {
        this.hasGap = false;
        this.emit({ type: 'reconnected' });
      }
      await this.read(body, connection);
    } catch (err) {
      if (this.connection !== connection) return;
      if (err instanceof ApiError && err.status === 401) {
        AppLogger.debug(TAG, 'open - the session is over');
        this.disconnect();
        return;
      }
      AppLogger.debug(TAG, `open - SSE connection interrupted: ${String(err)}`);
    }
    if (this.connection !== connection) return;
    this.closeConnection();
    this.hasGap = true;
    // A server that accepts the connection and closes it at once is not working yet
    if (openedAt !== null && Date.now() - openedAt >= MAX_WAIT_MS) this.failures = 0;
    this.scheduleRetry();
  }

  private async read(
    body: ReadableStream<Uint8Array>,
    connection: AbortController,
  ): Promise<void> {
    const parser = new SseParser();
    const reader = body.getReader();
    for (;;) {
      const { done, value } = await reader.read();
      if (done || this.connection !== connection) return;
      this.watchSilence(connection);
      const messages = parser.push(value);
      if (parser.lastEventId) this.lastEventId = parser.lastEventId;
      if (parser.retry !== null) {
        this.firstWait = Math.min(Math.max(parser.retry, FIRST_WAIT_MS), MAX_WAIT_MS);
      }
      for (const message of messages) {
        this.handleMessage(message);
        // A listener can end the session
        if (this.connection !== connection) return;
      }
    }
  }

  private watchSilence(connection: AbortController): void {
    this.lastByteAt = Date.now();
    clearTimeout(this.silenceTimer);
    this.silenceTimer = setTimeout(() => connection.abort(), MAX_SILENCE_MS);
  }

  private scheduleRetry(): void {
    const longest = Math.min(this.firstWait * 2 ** this.failures, MAX_WAIT_MS);
    this.failures += 1;
    // At random, so that the open pages do not come back all at the same time
    const wait = longest * (0.5 + Math.random() / 2);
    AppLogger.debug(TAG, `scheduleRetry - next attempt in ${Math.round(wait)} ms`);
    this.retryTimer = setTimeout(() => void this.open(), wait);
  }

  private handleMessage({ event, data }: SseMessage): void {
    if (!EVENT_NAMES.has(event)) return;
    try {
      this.emit({ type: event, payload: JSON.parse(data) } as ServerEvent);
    } catch (err) {
      AppLogger.warn(TAG, `${event} - invalid JSON payload: ${String(err)}`);
    }
  }

  private emit(event: ServerEvent): void {
    this.listeners.forEach((listener) => listener(event));
  }
}
