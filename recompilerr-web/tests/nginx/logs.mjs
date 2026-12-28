// Checks the logs and the /api/ proxy of nginx.conf with the nginx image of the Dockerfile.
// It needs Docker, so `npm test` does not run it: node --test tests/nginx/logs.mjs
import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { request as httpRequest } from 'node:http';
import { after, before, test } from 'node:test';
import { setTimeout as sleep } from 'node:timers/promises';
import { fileURLToPath } from 'node:url';

const path = (relative) => fileURLToPath(new URL(relative, import.meta.url));
const docker = (...args) => execFileSync('docker', args, { encoding: 'utf8' }).trim();

const IMAGE = readFileSync(path('../../Dockerfile'), 'utf8').match(/^FROM (nginx:\S+)/m)[1];
const QUERY = 'token=made-up-value';
const ROUTES_WITH_QUERY = [
  '/api/v1/events',
  '/api/v1/games/game-1/download',
  '/api/v1/games/game-1/build-logs/log-1',
];

let container;
let base;
let stream;
let page;
let part;
let largeSize;
let firmwareStatus;
let otherStatus;
let temporaryFiles;
let accessLog;
let errorLog;

async function request(uri, headers = {}) {
  const response = await fetch(base + uri, {
    headers: { Referer: `${base}/settings?code=made-up-code`, ...headers },
    signal: AbortSignal.timeout(10_000),
  });
  const chunks = [];
  try {
    for await (const chunk of response.body) {
      chunks.push({ at: performance.now(), text: Buffer.from(chunk).toString() });
    }
  } catch {
    // The upstream closed the connection in the middle of the answer
  }
  return { response, chunks };
}

/** Reads a large file only after nginx had time to take as much of it as it wants. */
async function readSlowly(uri) {
  const response = await fetch(base + uri, { signal: AbortSignal.timeout(30_000) });
  await sleep(1_000);
  temporaryFiles = docker('exec', container, 'find', '/var/cache/nginx', '-type', 'f');
  let size = 0;
  for await (const chunk of response.body) size += chunk.length;
  return size;
}

/** Announces more than other requests can send, and sends only the start. */
function sendLargeBody(uri) {
  return new Promise((resolve, reject) => {
    const upload = httpRequest(
      base + uri,
      { method: 'POST', headers: { 'Content-Length': 300 * 1024 * 1024 } },
      (response) => {
        resolve(response.statusCode);
        upload.destroy();
      },
    );
    upload.setTimeout(10_000, () => upload.destroy(new Error('no answer')));
    upload.on('error', reject);
    upload.write('start');
  });
}

async function waitUntil(check) {
  for (let attempt = 0; attempt < 100; attempt += 1) {
    if (await check()) return;
    await sleep(100);
  }
  throw new Error('nginx or its upstream did not answer in time');
}

before(async () => {
  container = docker(
    'run', '--detach', '--publish', '127.0.0.1::80', '--add-host', 'recompilerr-server:127.0.0.1',
    '--volume', `${path('../../nginx.conf')}:/etc/nginx/conf.d/default.conf:ro`,
    '--volume', `${path('./upstream.sh')}:/upstream.sh:ro`,
    IMAGE,
  );
  base = `http://${docker('port', container, '80/tcp').split('\n')[0]}`;
  await waitUntil(() => fetch(base).then((response) => response.ok, () => false));

  // Nothing listens on port 8080 yet
  for (const route of ROUTES_WITH_QUERY) await request(`${route}?${QUERY}`);
  await request('/api/v1/games');

  docker('exec', '--detach', container, 'nc', '-lk', '-p', '8080', '-e', 'sh', '/upstream.sh');
  await waitUntil(async () => (await request('/api/v1/health')).response.ok);

  for (const route of ROUTES_WITH_QUERY) await request(`${route}?${QUERY}&mode=cut`);
  await request('/api/v1/users?mode=cut');
  stream = await request(`/api/v1/events?${QUERY}`);
  part = await request(`/api/v1/games/game-1/download?${QUERY}&mode=part`, {
    Range: 'bytes=5-', 'If-Range': '"sample"', 'If-Match': '"sample"',
  });
  largeSize = await readSlowly(`/api/v1/games/game-1/download?${QUERY}&mode=large`);
  page = await request('/settings?code=made-up-code');
  firmwareStatus = await sendLargeBody('/api/v1/consoles/switch/firmware');
  otherStatus = await sendLargeBody('/api/v1/consoles/switch/keys');

  // Each request writes its errors before its line of the access log
  await request('/last-request');
  await waitUntil(() => {
    const logs = spawnSync('docker', ['logs', container], { encoding: 'utf8' });
    accessLog = logs.stdout;
    errorLog = logs.stderr;
    return accessLog.includes('/last-request');
  });
});

after(() => {
  if (container) docker('rm', '--force', '--volumes', container);
});

test('the access log has the path and the status, without query strings', () => {
  for (const route of ROUTES_WITH_QUERY) {
    assert.ok(accessLog.includes(`"GET ${route} HTTP/1.1" 502 `), accessLog);
    assert.ok(accessLog.includes(`"GET ${route} HTTP/1.1" 200 `), accessLog);
  }
  assert.ok(accessLog.includes(`"${base}/settings"`), accessLog);
  assert.ok(!accessLog.includes('made-up'), accessLog);
});

test('the error log has no query string of the routes that need one', () => {
  assert.ok(!errorLog.includes(QUERY), errorLog);
});

test('the error log keeps the errors of the other routes', () => {
  assert.match(errorLog, /connect\(\) failed .*"GET \/api\/v1\/games HTTP/);
  assert.match(errorLog, /upstream prematurely closed connection .*"GET \/api\/v1\/users\?mode=cut HTTP/);
});

test('pages ask the browser to send only the origin as the referrer', () => {
  assert.equal(page.response.headers.get('referrer-policy'), 'strict-origin');
});

test('the event stream is not buffered and keeps the proxy headers', () => {
  assert.equal(stream.response.headers.get('content-type'), 'text/event-stream');
  const [first, last] = [stream.chunks[0], stream.chunks.at(-1)];
  assert.match(last.text, /data: last/);
  assert.ok(last.at - first.at > 500, 'the first event waited for the last one');
  assert.ok(first.text.includes(`Host: ${new URL(base).hostname}|`), first.text);
  for (const header of ['X-Real-IP', 'X-Forwarded-For', 'X-Forwarded-Proto']) {
    assert.ok(first.text.includes(`${header}: `), first.text);
  }
  assert.ok(!first.text.includes('Connection:'), first.text);
});

test('a download can go on: the headers of a part go through in both directions', () => {
  const { response, chunks } = part;
  const received = chunks.map((chunk) => chunk.text).join('');
  assert.equal(response.status, 206);
  assert.equal(response.headers.get('content-range'), `bytes 5-${received.length + 4}/900`);
  assert.equal(response.headers.get('accept-ranges'), 'bytes');
  assert.equal(response.headers.get('etag'), '"sample"');
  for (const header of ['range: bytes=5-', 'if-range: "sample"', 'if-match: "sample"']) {
    assert.ok(received.toLowerCase().includes(`${header}|`), received);
  }
});

test('a large download is complete and is not written to the disk of nginx', () => {
  assert.equal(largeSize, 209_715_200);
  assert.equal(temporaryFiles, '');
});

test('only a firmware can be larger than a part of an upload, and it is not stored first', () => {
  assert.equal(firmwareStatus, 200);
  assert.equal(otherStatus, 413);
});
