import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { ApiClient } from '../../src/data/remote/ApiClient';
import { ApiError } from '../../src/data/remote/ApiError';
import { HttpError } from '../../src/data/remote/HttpError';
import { NetworkError } from '../../src/data/remote/NetworkError';
import { TokenStore } from '../../src/data/remote/TokenStore';

const realFetch = globalThis.fetch;
let answer: () => Response;
let client: ApiClient;
let signedOut: boolean;

const json = (status: number, body: unknown, headers: Record<string, string> = {}) =>
  new Response(JSON.stringify(body), {
    status,
    headers: { 'Content-Type': 'application/json', ...headers },
  });

const failure = async (): Promise<unknown> =>
  client.requestJson('/api/v1/games').then(
    () => undefined,
    (err: unknown) => err,
  );

beforeEach(() => {
  globalThis.fetch = async (_url, init) => {
    init?.signal?.throwIfAborted();
    return answer();
  };
  const tokenStore = new TokenStore();
  tokenStore.setToken('synthetic-token');
  client = new ApiClient(tokenStore, '');
  signedOut = false;
  client.onUnauthorized(() => {
    signedOut = true;
  });
});

afterEach(() => {
  globalThis.fetch = realFetch;
});

describe('ApiClient errors', () => {
  it('reads the code, the text and the values of an API error', async () => {
    answer = () => json(400, { error: 'too short', code: 'password_too_short', params: { min: 8 } });
    const err = await failure();
    expect(err).toBeInstanceOf(ApiError);
    expect(err).not.toBeInstanceOf(HttpError);
    expect(err).toMatchObject({
      status: 400,
      message: 'too short',
      code: 'password_too_short',
      params: { min: 8 },
    });
  });

  it.each([
    ['5', 5],
    ['Wed, 21 Oct 2026 07:28:00 GMT', undefined],
    [undefined, undefined],
  ])('reads the seconds of Retry-After: %s', async (header, seconds) => {
    const headers: Record<string, string> = header ? { 'Retry-After': header } : {};
    answer = () => json(429, { error: 'raw', code: 'too_many_login_attempts' }, headers);
    expect(await failure()).toHaveProperty('retryAfterSeconds', seconds);
    answer = () => new Response('busy', { status: 503, headers });
    expect(await failure()).toHaveProperty('retryAfterSeconds', seconds);
  });

  it('does not take the page of a proxy for a message', async () => {
    const html = { 'Content-Type': 'text/html' };
    answer = () => new Response('<html>413</html>', { status: 413, headers: html });
    expect(await failure()).toMatchObject({ name: 'HttpError', status: 413, message: 'HTTP 413' });
    answer = () => new Response('not JSON', { status: 502, headers: { 'Content-Type': 'application/json' } });
    expect(await failure()).toMatchObject({ name: 'HttpError', status: 502 });
  });

  it('tells a network failure from a cancelled request', async () => {
    answer = () => {
      throw new TypeError('Failed to fetch');
    };
    expect(await failure()).toBeInstanceOf(NetworkError);

    const controller = new AbortController();
    controller.abort();
    const { signal } = controller;
    await expect(client.requestJson('/api/v1/games', { signal })).rejects.toHaveProperty(
      'name',
      'AbortError',
    );
  });

  it('ends the session with a 401, but not for a wrong current password', async () => {
    answer = () => json(401, { error: 'raw', code: 'current_password_incorrect' });
    await failure();
    expect(signedOut).toBe(false);
    expect(client.getToken()).toBe('synthetic-token');

    answer = () => json(401, { error: 'raw', code: 'session_invalid' });
    await failure();
    expect(signedOut).toBe(true);
    expect(client.getToken()).toBeNull();
  });
});
