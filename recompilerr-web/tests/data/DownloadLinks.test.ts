import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { ApiClient } from '../../src/data/remote/ApiClient';
import { EventStreamClient } from '../../src/data/remote/EventStreamClient';
import { TokenStore } from '../../src/data/remote/TokenStore';
import { GameRepositoryImpl } from '../../src/data/repo/GameRepositoryImpl';

const realFetch = globalThis.fetch;
let requests: { url: string; method?: string; authorization: string | null }[];
let answer: () => Response;
let repository: GameRepositoryImpl;

beforeEach(() => {
  requests = [];
  globalThis.fetch = async (url, init) => {
    const authorization = new Headers(init?.headers).get('Authorization');
    requests.push({ url: String(url), method: init?.method, authorization });
    return answer();
  };
  const tokenStore = new TokenStore();
  tokenStore.setToken('synthetic-token');
  const client = new ApiClient(tokenStore, 'https://server.example/');
  repository = new GameRepositoryImpl(client, new EventStreamClient(client));
});

afterEach(() => {
  globalThis.fetch = realFetch;
});

describe('download links', () => {
  it.each([
    ['a build', () => repository.createDownloadUrl('a b', 'linux', 'art/1'), '/a%20b/download?os=linux&artifact_id=art%2F1'],
    ['the current build', () => repository.createDownloadUrl('a', 'linux'), '/a/download?os=linux'],
    ['a build log', () => repository.createBuildLogUrl('a', 'log/1'), '/a/build-logs/log%2F1'],
  ])('asks for the link of %s with the session in a header', async (_name, create, path) => {
    answer = () => Response.json({ url: '/api/v1/games/a/file?ticket=sample', expires_in_secs: 300 });
    expect(await create()).toBe('https://server.example/api/v1/games/a/file?ticket=sample');
    expect(requests).toEqual([
      {
        url: `https://server.example/api/v1/games${path}`,
        method: 'POST',
        authorization: 'Bearer synthetic-token',
      },
    ]);
  });

  it('fails with an older server, which only knows GET for that address', async () => {
    answer = () => new Response(null, { status: 405, headers: { Allow: 'GET,HEAD' } });
    await expect(repository.createDownloadUrl('a')).rejects.toMatchObject({ status: 405 });
  });
});
