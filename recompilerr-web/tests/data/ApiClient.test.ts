import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { ApiClient } from '../../src/data/remote/ApiClient';
import { ApiError } from '../../src/data/remote/ApiError';
import { TokenStore } from '../../src/data/remote/TokenStore';
import { EventStreamClient } from '../../src/data/remote/EventStreamClient';
import { GameRepositoryImpl } from '../../src/data/repo/GameRepositoryImpl';
import { SettingsRepositoryImpl } from '../../src/data/repo/SettingsRepositoryImpl';
import { Deferred } from '../fakes/Deferred';

const json = (status: number, body: unknown) =>
  new Response(JSON.stringify(body), {
    status,
    headers: { 'content-type': 'application/json' },
  });

describe('ApiClient activity', () => {
  const realFetch = globalThis.fetch;
  let client: ApiClient;
  let answers: Deferred<Response>[];

  beforeEach(() => {
    client = new ApiClient(new TokenStore());
    answers = [];
    // Fake server: the test gives each answer, and an aborted request fails like in a browser
    globalThis.fetch = (_url, init) => {
      const answer = new Deferred<Response>();
      answers.push(answer);
      init?.signal?.addEventListener('abort', () =>
        answer.reject(new DOMException('Aborted', 'AbortError')),
      );
      return answer.promise;
    };
  });

  afterEach(() => {
    globalThis.fetch = realFetch;
  });

  it('stays active until the last of the requests ends', async () => {
    const changes: boolean[] = [];
    client.activity.subscribe(() => changes.push(client.activity.isActive()));
    const first = client.requestJson('/a');
    const second = client.requestFormData('/b', new FormData());
    expect(client.activity.isActive()).toBe(true);

    answers[0].resolve(json(200, {}));
    await first;
    expect(client.activity.isActive()).toBe(true);
    answers[1].resolve(json(200, {}));
    await second;
    expect(changes).toEqual([true, true, true, false]);
  });

  it.each([
    ['a network error', (a: Deferred<Response>) => a.reject(new TypeError('Failed to fetch'))],
    ['a server error', (a: Deferred<Response>) => a.resolve(json(500, { error: 'x' }))],
    [
      'an answer that is not valid JSON',
      (a: Deferred<Response>) =>
        a.resolve(new Response('{', { headers: { 'content-type': 'application/json' } })),
    ],
  ])('ends after %s', async (_name, answer) => {
    const request = client.requestJson('/a');
    answer(answers[0]);
    await expect(request).rejects.toThrow();
    expect(client.activity.isActive()).toBe(false);
  });

  it('ends after an aborted request', async () => {
    const controller = new AbortController();
    const request = client.requestJson('/a', { signal: controller.signal });
    controller.abort();
    await expect(request).rejects.toThrow('Aborted');
    expect(client.activity.isActive()).toBe(false);
  });

  it('ends after a 401, even if a listener of the closed session fails', async () => {
    client.setToken('synthetic-token');
    client.onUnauthorized(() => {
      throw new Error('listener failed');
    });
    const failing = client.requestJson('/a');
    answers[0].resolve(json(401, { error: 'Unauthorized' }));
    await expect(failing).rejects.toThrow('listener failed');
    expect(client.activity.isActive()).toBe(false);

    const plain = client.requestJson('/a');
    answers[1].resolve(json(401, { error: 'Unauthorized' }));
    await expect(plain).rejects.toBeInstanceOf(ApiError);
    expect(client.activity.isActive()).toBe(false);
  });

  it('leaves out the upload and the reloads that nobody asked for', async () => {
    const games = new GameRepositoryImpl(client, new EventStreamClient(client));
    const settings = new SettingsRepositoryImpl(client);
    const background = [
      games.uploadChunk('up-1', 0, new Blob(['x'])),
      games.completeUpload('up-1'),
      settings.getSettings({ background: true }),
      settings.getCloudStatus({ background: true }),
    ];
    expect(answers).toHaveLength(background.length);
    expect(client.activity.isActive()).toBe(false);
    answers.forEach((answer) => answer.resolve(json(200, {})));
    await Promise.all(background);

    const asked = settings.getSettings();
    expect(client.activity.isActive()).toBe(true);
    answers[background.length].resolve(json(200, {}));
    await asked;
    expect(client.activity.isActive()).toBe(false);
  });

  it('does not end a request twice', () => {
    const endFirst = client.activity.begin();
    client.activity.begin();
    endFirst();
    endFirst();
    expect(client.activity.isActive()).toBe(true);
  });
});
