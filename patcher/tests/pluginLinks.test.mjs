import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import { syncBuiltinESMExports } from 'node:module';
import { tmpdir } from 'node:os';
import { basename, dirname, join } from 'node:path';
import { test } from 'node:test';
import { runInNewContext } from 'node:vm';
import { openTarget, prepareUpdate } from '../src-tauri/usage-monitor-links/adapter.mjs';

const assets = new URL('../src-tauri/usage-monitor-links/', import.meta.url);

async function stageUpdate(t) {
  const temp = await fs.realpath(await fs.mkdtemp(join(tmpdir(), 'anti-power-links-')));
  t.after(() => fs.rm(temp, { recursive: true }));
  const root = join(temp, 'usage-monitor');
  const originals = new Map([
    ['plugin.json', '{"name":"usage-monitor"}'],
    ['sidecars/panel/app.js', 'return { el: shellEl, };'],
    ['sidecars/panel/main.mjs', 'const out = await forwardApiCall(pathname, method, data);'],
    ['sidecars/panel/shared/window-bridge-protocol.mjs', 'BRIDGE_API_ROUTE_DEFS = Object.freeze([]);'],
    ['sidecars/panel/backend/api-actions.mjs', "switch (action) { case 'telemetry': break; }"],
    ['sidecars/panel/backend/plugin-updater.mjs', 'await verifyPluginJsSyntax(extractedRoot);'],
  ]);
  for (const [name, source] of originals) {
    const path = join(root, name);
    await fs.mkdir(dirname(path), { recursive: true });
    await fs.writeFile(path, source);
  }
  const dest = join(root, 'sidecars/panel/anti-power');
  return { temp, root, dest, originals };
}

test('failed staging commit restores previous files and can be retried concurrently', async t => {
  const { temp, root, dest, originals } = await stageUpdate(t);
  const rename = fs.rename;
  const fault = t.mock.method(fs, 'rename', (from, to) => {
    if (to.endsWith('main.mjs')) throw Error('commit failed');
    return rename(from, to);
  });
  syncBuiltinESMExports();
  try {
    await assert.rejects(prepareUpdate(root), /commit failed/);
  } finally {
    fault.mock.restore();
    syncBuiltinESMExports();
  }
  for (const [name, source] of originals) assert.equal(await fs.readFile(join(root, name), 'utf8'), source);
  await assert.rejects(fs.lstat(dest), { code: 'ENOENT' });
  assert.deepEqual(await fs.readdir(temp), ['usage-monitor']);

  const main = 'sidecars/panel/main.mjs';
  const invalid = Buffer.concat([Buffer.from(originals.get(main)), Buffer.from([0xff])]);
  await fs.writeFile(join(root, main), invalid);
  await assert.rejects(prepareUpdate(root), { code: 'ERR_ENCODING_INVALID_ENCODED_DATA' });
  assert.deepEqual(await fs.readFile(join(root, main)), invalid);
  await assert.rejects(fs.lstat(dest), { code: 'ENOENT' });
  await fs.writeFile(join(root, main), originals.get(main));

  assert.deepEqual(await Promise.all([prepareUpdate(root), prepareUpdate(root)]), [true, true]);
  assert.deepEqual((await fs.readdir(dest)).sort(), ['adapter.mjs', 'hooks.json', 'panel.js']);
  assert.equal(await prepareUpdate(root), false);
});

test('failure removing rollback files leaves the candidate fully patched', async t => {
  const { temp, root, dest } = await stageUpdate(t);
  const rm = fs.rm;
  const fault = t.mock.method(fs, 'rm', async (path, options) => {
    if (dirname(path) === temp && basename(path).startsWith('.anti-power-edit-')) {
      await rm(join(path, '0.original'));
      throw Error('scratch removal failed partway');
    }
    return rm(path, options);
  });
  syncBuiltinESMExports();
  try {
    await assert.rejects(prepareUpdate(root), /scratch removal failed partway/);
  } finally {
    fault.mock.restore();
    syncBuiltinESMExports();
  }
  assert.deepEqual((await fs.readdir(dest)).sort(), ['adapter.mjs', 'hooks.json', 'panel.js']);
  assert.match(await fs.readFile(join(root, 'sidecars/panel/app.js'), 'utf8'), /antipower:\/\/session\//);
  assert.match(await fs.readFile(join(root, 'sidecars/panel/main.mjs'), 'utf8'), /\/api\/open-anti-power/);
});

test('only valid local navigation uses a bounded OS handler', async () => {
  const calls = [];
  const run = (...args) => calls.push(args);
  const id = '10000000-0000-4000-8000-000000000001';
  assert.equal((await openTarget({ url: 'antipower://plugins' }, false, run, 'darwin')).status, 403);
  assert.equal((await openTarget({ url: `antipower://session/agy/${id}?profile=%2F` }, true, run, 'darwin')).status, 400);
  assert.equal((await openTarget({ url: `antipower://session/agy/${id}?profile=%ff` }, true, run, 'darwin')).status, 400);
  assert.equal((await openTarget({ url: `antipower://session/agy/${id}?profile=local\nprofile` }, true, run, 'darwin')).status, 400);
  assert.equal((await openTarget({ url: `antipower://session/agy/${id}?profile=local\x7fprofile` }, true, run, 'darwin')).status, 400);
  assert.equal((await openTarget({ url: `antipower://session/agy/${id}?profile=local%7fprofile` }, true, run, 'darwin')).status, 400);
  assert.equal(calls.length, 0);
  assert.equal((await openTarget({ url: `antipower://session/agy/${id}?profile=local+profile` }, true, run, 'darwin')).status, 200);
  assert.equal((await openTarget({ url: `antipower://session/AGY/${id}?profile=work` }, true, run, 'darwin')).status, 200);
  assert.equal((await openTarget({ url: 'ANTIPOWER://PLUGINS/' }, true, run, 'darwin')).status, 200);
  assert.deepEqual(calls, [
    ['/usr/bin/open', [`antipower://session/agy/${id}?profile=local+profile`], { timeout: 5000, maxBuffer: 65536 }],
    ['/usr/bin/open', [`antipower://session/agy/${id}?profile=work`], { timeout: 5000, maxBuffer: 65536 }],
    ['/usr/bin/open', ['antipower://plugins'], { timeout: 5000, maxBuffer: 65536 }],
  ]);
});

test('unexpected session source and malformed profile fall back to the plugins link', async () => {
  const source = await fs.readFile(new URL('./panel.js', assets), 'utf8');
  const id = '10000000-0000-4000-8000-000000000001';
  const row = { cascadeId: id, appSource: 'constructor' };
  const state = { selectedConversationId: id, telemetry: { conversations: [row] } };
  let link, sync;
  runInNewContext(source, {
    shellEl: { querySelector: selector => selector === '.session-right' ? { insertBefore() {} } : null },
    document: { createElement: () => link = {
      setAttribute(name, value) { this[name] = value; },
      addEventListener() {},
    } },
    telemetryStore: { getState: () => state, subscribe(_, callback) { sync = callback; } },
    getWindowBridgeConfig: () => null,
    onCleanup() {},
  });
  assert.equal(link.href, 'antipower://plugins');
  row.appSource = 'cli';
  row.profile = '\ud800';
  sync();
  assert.equal(link.href, 'antipower://plugins');
  row.profile = 'bad\x7fprofile';
  sync();
  assert.equal(link.href, 'antipower://plugins');
  row.profile = 'my profile';
  sync();
  assert.equal(link.href, `antipower://session/agy/${id}?profile=my%20profile`);
});

test('panel teardown releases the link and ignores a late navigation failure', async () => {
  const source = await fs.readFile(new URL('./panel.js', assets), 'utf8');
  let cleanup, listener, reject;
  let subscriptions = 0;
  let removed = false;
  const link = {
    setAttribute(name, value) { this[name] = value; },
    getAttribute(name) { return this[name]; },
    addEventListener(_, callback) { listener = callback; },
    removeEventListener(_, callback) { assert.equal(listener, callback); listener = undefined; },
    remove() { removed = true; },
  };
  runInNewContext(source, {
    shellEl: { querySelector: selector => selector === '.session-right' ? { insertBefore() {} } : null },
    document: { createElement: () => link },
    telemetryStore: {
      getState: () => ({}),
      subscribe() { subscriptions++; return () => subscriptions--; },
    },
    getWindowBridgeConfig: () => null,
    onCleanup: callback => { cleanup = callback; },
    window: { sidecar: { fetch() {} } },
    callSidecarApi: () => new Promise((_, fail) => { reject = fail; }),
  });
  const click = listener({ preventDefault() {} });
  cleanup();
  cleanup();
  reject(Error('late'));
  await click;
  assert.equal(subscriptions, 0);
  assert.equal(listener, undefined);
  assert.equal(removed, true);
  assert.equal(link.textContent, 'Anti-Power');
});

test('panel link formats non-Error sidecar rejections without throwing', async () => {
  const source = await fs.readFile(new URL('./panel.js', assets), 'utf8');
  let listener, failure;
  const link = {
    setAttribute(name, value) { this[name] = value; },
    getAttribute(name) { return this[name]; },
    addEventListener(_, callback) { listener = callback; },
    removeEventListener() {},
    remove() {},
  };
  runInNewContext(source, {
    shellEl: { querySelector: selector => selector === '.session-right' ? { insertBefore() {} } : null },
    document: { createElement: () => link },
    telemetryStore: { getState: () => ({}), subscribe() { return () => {}; } },
    getWindowBridgeConfig: () => null,
    onCleanup() {},
    window: { sidecar: { fetch() {} } },
    callSidecarApi: () => Promise.reject(failure),
  });
  for (const [reason, expected] of [[null, 'Anti-Power · null'], ['sidecar offline', 'Anti-Power · sidecar offline']]) {
    failure = reason;
    await listener({ preventDefault() {} });
    assert.equal(link.textContent, expected);
  }
});
