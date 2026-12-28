import type { FakeEventConnection } from './FakeEventConnection';

/** Answers `fetch` as the event stream of the server, and keeps every connection. */
export class FakeEventServer {
  connections: FakeEventConnection[] = [];
  /** Gives another answer to the next connections, or rejects as an unreachable server. */
  failure: (() => Response | Promise<Response>) | null = null;

  readonly fetch = async (url: RequestInfo | URL, init?: RequestInit): Promise<Response> => {
    const signal = init!.signal!;
    const connection: FakeEventConnection = {
      url: String(url),
      headers: new Headers(init?.headers),
      isOpen: true,
      send: () => undefined,
      close: () => undefined,
    };
    this.connections.push(connection);
    signal.addEventListener('abort', () => {
      connection.isOpen = false;
    });
    if (this.failure) {
      connection.isOpen = false;
      const aborted = new Promise<Response>((_resolve, reject) => {
        signal.addEventListener('abort', () => reject(signal.reason as Error));
      });
      return Promise.race([this.failure(), aborted]);
    }
    const body = new ReadableStream<Uint8Array>({
      start: (controller) => {
        connection.send = (text) => controller.enqueue(new TextEncoder().encode(text));
        connection.close = () => {
          connection.isOpen = false;
          controller.close();
        };
        signal.addEventListener('abort', () => controller.error(signal.reason));
      },
    });
    return new Response(body, { headers: { 'Content-Type': 'text/event-stream' } });
  };

  get last(): FakeEventConnection {
    return this.connections[this.connections.length - 1];
  }

  get openCount(): number {
    return this.connections.filter((connection) => connection.isOpen).length;
  }
}
