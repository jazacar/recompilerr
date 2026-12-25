import { AppLogger } from '../../util/AppLogger';
import type { BuildMetrics } from '../model/BuildMetrics';
import type { Game } from '../model/Game';
import type { ServerEvent } from '../model/ServerEvent';
import type { ServerStatus } from '../model/ServerStatus';
import type { ApiClient } from './ApiClient';

const TAG = 'EventStreamClient';

export class EventStreamClient {
  private readonly apiClient: ApiClient;
  private eventSource: EventSource | null = null;
  private listeners = new Set<(event: ServerEvent) => void>();

  constructor(apiClient: ApiClient) {
    this.apiClient = apiClient;
  }

  subscribe(listener: (event: ServerEvent) => void): () => void {
    this.listeners.add(listener);
    if (!this.eventSource) {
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
    if (typeof EventSource === 'undefined') {
      AppLogger.debug(TAG, 'connect - EventSource unavailable in environment');
      return;
    }
    const token = this.apiClient.getToken();
    if (!token) {
      AppLogger.debug(TAG, 'connect - skipped because no auth token present');
      return;
    }
    this.disconnect();
    const url = this.apiClient.buildUrl(`/api/v1/events?token=${encodeURIComponent(token)}`);
    AppLogger.debug(TAG, 'connect - opening SSE stream');
    const source = new EventSource(url);

    source.addEventListener('game_updated', (ev) => {
      try {
        const payload = JSON.parse((ev as MessageEvent<string>).data) as Game;
        this.emit({ type: 'game_updated', payload });
      } catch (err) {
        AppLogger.warn(TAG, `game_updated - invalid JSON payload: ${String(err)}`);
      }
    });

    source.addEventListener('game_deleted', (ev) => {
      try {
        const payload = JSON.parse((ev as MessageEvent<string>).data) as { id: string };
        this.emit({ type: 'game_deleted', payload });
      } catch (err) {
        AppLogger.warn(TAG, `game_deleted - invalid JSON payload: ${String(err)}`);
      }
    });

    source.addEventListener('server_status', (ev) => {
      try {
        const payload = JSON.parse((ev as MessageEvent<string>).data) as ServerStatus;
        this.emit({ type: 'server_status', payload });
      } catch (err) {
        AppLogger.warn(TAG, `server_status - invalid JSON payload: ${String(err)}`);
      }
    });

    source.addEventListener('build_metrics', (ev) => {
      try {
        const payload = JSON.parse((ev as MessageEvent<string>).data) as BuildMetrics;
        this.emit({ type: 'build_metrics', payload });
      } catch (err) {
        AppLogger.warn(TAG, `build_metrics - invalid JSON payload: ${String(err)}`);
      }
    });

    source.onerror = () => {
      AppLogger.debug(TAG, 'connect - SSE connection interrupted; browser will retry');
    };

    this.eventSource = source;
  }

  disconnect(): void {
    if (this.eventSource) {
      AppLogger.debug(TAG, 'disconnect - closing SSE stream');
      this.eventSource.close();
      this.eventSource = null;
    }
  }

  private emit(event: ServerEvent): void {
    this.listeners.forEach((listener) => listener(event));
  }
}
