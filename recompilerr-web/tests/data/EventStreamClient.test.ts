import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ServerEvent } from '../../src/data/model/ServerEvent';
import { ApiClient } from '../../src/data/remote/ApiClient';
import { EventStreamClient } from '../../src/data/remote/EventStreamClient';
import { TokenStore } from '../../src/data/remote/TokenStore';
import { FakeEventServer } from '../fakes/FakeEventServer';

const realFetch = globalThis.fetch;
const MINUTE = 60_000;

let server: FakeEventServer;
let api: ApiClient;
let client: EventStreamClient;
let events: ServerEvent[];
let signedOut: number;

const flush = () => vi.advanceTimersByTimeAsync(0);
const deleted = (id: string) => `event: game_deleted\ndata: {"id":"${id}"}\n\n`;
const types = () => events.map((event) => event.type);
const badGateway = () => new Response('<html></html>', { status: 502 });

async function subscribe(): Promise<() => void> {
  const unsubscribe = client.subscribe((event) => events.push(event));
  await flush();
  return unsubscribe;
}

beforeEach(() => {
  vi.useFakeTimers();
  server = new FakeEventServer();
  globalThis.fetch = server.fetch;
  api = new ApiClient(new TokenStore(), '');
  api.setToken('synthetic-token');
  client = new EventStreamClient(api);
  events = [];
  signedOut = 0;
  api.onUnauthorized(() => {
    signedOut += 1;
  });
});

afterEach(() => {
  client.disconnect();
  vi.useRealTimers();
  globalThis.fetch = realFetch;
});

describe('EventStreamClient', () => {
  it('sends the token in a header and not in the address', async () => {
    await subscribe();
    expect(server.last.url).toBe('/api/v1/events');
    expect(server.last.headers.get('Authorization')).toBe('Bearer synthetic-token');
  });

  it('gives the known events to the listeners and goes on after a wrong one', async () => {
    await subscribe();
    server.last.send('event: game_updated\ndata: {"id":"a"}\n\nevent: other\ndata: {}\n\n');
    server.last.send('event: server_status\ndata: {wrong\n\n');
    server.last.send(`event: build_metrics\ndata: {"game_id":"a"}\n\n${deleted('b')}`);
    await flush();
    expect(events).toEqual([
      { type: 'game_updated', payload: { id: 'a' } },
      { type: 'build_metrics', payload: { game_id: 'a' } },
      { type: 'game_deleted', payload: { id: 'b' } },
    ]);
    expect(server.connections).toHaveLength(1);
  });

  it('comes back after a long outage with answers of a proxy', async () => {
    await subscribe();
    server.failure = badGateway;
    server.last.close();
    await vi.advanceTimersByTimeAsync(10 * MINUTE);
    const attempts = server.connections.length;
    // The waits grow up to 30 seconds, and never stop
    expect(attempts).toBeGreaterThan(20);
    expect(attempts).toBeLessThan(50);
    expect(events).toEqual([]);

    server.failure = null;
    await vi.advanceTimersByTimeAsync(30_000);
    server.last.send(deleted('a'));
    await flush();
    expect(types()).toEqual(['reconnected', 'game_deleted']);
    expect(server.openCount).toBe(1);
  });

  it.each([
    ['the network fails', () => Promise.reject(new TypeError('Failed to fetch'))],
    ['a proxy answers with a page', () => new Response('<html></html>', { headers: { 'Content-Type': 'text/html' } })],
    ['the server refuses it for now', () => Response.json({ error: 'busy', code: 'busy' }, { status: 503 })],
  ])('tries again when %s in the first connection', async (_name, failure) => {
    server.failure = failure;
    await subscribe();
    server.failure = null;
    await vi.advanceTimersByTimeAsync(1_000);
    expect(server.openCount).toBe(1);
    // The page may have loaded its data before the connection
    expect(types()).toEqual(['reconnected']);
    expect(signedOut).toBe(0);
  });

  it('waits more each time for a server that closes the connection at once', async () => {
    await subscribe();
    for (let i = 0; i < 60; i += 1) {
      if (server.last.isOpen) server.last.close();
      await vi.advanceTimersByTimeAsync(1_000);
    }
    expect(server.connections.length).toBeLessThan(10);
  });

  it('waits little again after a connection that worked', async () => {
    server.failure = badGateway;
    await subscribe();
    await vi.advanceTimersByTimeAsync(5 * MINUTE);
    server.failure = null;
    await vi.advanceTimersByTimeAsync(30_000);
    server.last.send(': ping\n\n');
    await vi.advanceTimersByTimeAsync(30_000);
    server.last.close();
    const before = server.connections.length;
    await vi.advanceTimersByTimeAsync(1_000);
    expect(server.connections.length).toBe(before + 1);
  });

  it('connects at once when the browser is online or the tab is visible again', async () => {
    server.failure = badGateway;
    await subscribe();
    await vi.advanceTimersByTimeAsync(5 * MINUTE);
    server.failure = null;
    const before = server.connections.length;

    window.dispatchEvent(new Event('online'));
    await flush();
    expect(server.connections.length).toBe(before + 1);
    expect(types()).toEqual(['reconnected']);

    server.last.close();
    await flush();
    document.dispatchEvent(new Event('visibilitychange'));
    await flush();
    expect(server.connections.length).toBe(before + 2);
    // The connection works: nothing to do
    document.dispatchEvent(new Event('visibilitychange'));
    await flush();
    expect(server.connections.length).toBe(before + 2);
    expect(server.openCount).toBe(1);
  });

  it('replaces a connection that is silent, and keeps one that only has keepalives', async () => {
    await subscribe();
    for (let i = 0; i < 20; i += 1) {
      await vi.advanceTimersByTimeAsync(15_000);
      server.last.send(': ping\n\n');
    }
    expect(server.connections).toHaveLength(1);

    await vi.advanceTimersByTimeAsync(47_000);
    expect(server.connections).toHaveLength(2);
    expect(server.openCount).toBe(1);
    expect(types()).toEqual(['reconnected']);
  });

  it('gives up an attempt without an answer', async () => {
    server.failure = () => new Promise<Response>(() => undefined);
    await subscribe();
    await vi.advanceTimersByTimeAsync(47_000);
    expect(server.connections).toHaveLength(2);
  });

  it('ends the session with a 401 and does not try again', async () => {
    await subscribe();
    server.failure = () =>
      Response.json({ error: 'expired', code: 'session_invalid' }, { status: 401 });
    server.last.close();
    await vi.advanceTimersByTimeAsync(5 * MINUTE);
    window.dispatchEvent(new Event('online'));
    await flush();
    expect(server.connections).toHaveLength(2);
    expect(signedOut).toBe(1);
    expect(api.getToken()).toBeNull();
  });

  it('closes the connection and the retries when nobody listens', async () => {
    const unsubscribe = await subscribe();
    unsubscribe();
    expect(server.openCount).toBe(0);

    server.failure = badGateway;
    const unsubscribeAgain = await subscribe();
    unsubscribeAgain();
    const before = server.connections.length;
    window.dispatchEvent(new Event('online'));
    document.dispatchEvent(new Event('visibilitychange'));
    await vi.advanceTimersByTimeAsync(5 * MINUTE);
    expect(server.connections.length).toBe(before);
  });

  it('uses the new token after a change of user, with one connection', async () => {
    const unsubscribe = await subscribe();
    client.disconnect();
    api.clearToken();
    unsubscribe();
    api.setToken('synthetic-token-2');
    await subscribe();
    expect(server.connections).toHaveLength(2);
    expect(server.openCount).toBe(1);
    expect(server.last.headers.get('Authorization')).toBe('Bearer synthetic-token-2');
    // A new session has nothing to recover
    expect(events).toEqual([]);
  });

  it('stops in the middle of a chunk when a listener closes the session', async () => {
    client.subscribe((event) => {
      events.push(event);
      client.disconnect();
    });
    await flush();
    server.last.send(deleted('a') + deleted('b'));
    await flush();
    expect(events).toHaveLength(1);
    expect(server.openCount).toBe(0);
  });

  it('follows the id and the wait of the server', async () => {
    await subscribe();
    server.last.send(`id: 7\nretry: 10000\n${deleted('a')}`);
    await flush();
    server.last.close();
    await vi.advanceTimersByTimeAsync(4_900);
    expect(server.connections).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(5_100);
    expect(server.connections).toHaveLength(2);
    expect(server.last.headers.get('Last-Event-ID')).toBe('7');
  });

  it('waits also when the server asks for no wait', async () => {
    await subscribe();
    server.last.send(`retry: 0\n${deleted('a')}`);
    await flush();
    server.failure = badGateway;
    server.last.close();
    await vi.advanceTimersByTimeAsync(400);
    expect(server.connections).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(MINUTE);
    expect(server.connections.length).toBeLessThan(12);
  });
});
