import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import { syncBuiltinESMExports } from 'node:module';
import { tmpdir } from 'node:os';
import { basename, dirname, join } from 'node:path';
import { test } from 'node:test';
import { runInNewContext } from 'node:vm';
import { openTarget, prepareUpdate } from '../src-tauri/usage-monitor-links/adapter.mjs';

const panelScript = await fs.readFile(new URL('../src-tauri/usage-monitor-links/panel.js', import.meta.url), 'utf8');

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
  const open = async (url, local = true) => (await openTarget({ url }, local, run, 'darwin')).status;
  const session = `antipower://session/agy/${id}`;
  assert.equal(await open('antipower://plugins', false), 403);
  for (const profile of ['%2F', '%ff', 'local\nprofile', 'local\x7fprofile', 'local%7fprofile']) {
    assert.equal(await open(`${session}?profile=${profile}`), 400, profile);
  }
  assert.equal(calls.length, 0);
  assert.equal(await open(`${session}?profile=local+profile`), 200);
  assert.equal(await open(`antipower://session/AGY/${id}?profile=work`), 200);
  assert.equal(await open('ANTIPOWER://PLUGINS/'), 200);
  assert.deepEqual(calls, [
    ['/usr/bin/open', [`antipower://session/agy/${id}?profile=local+profile`], { timeout: 5000, maxBuffer: 65536 }],
    ['/usr/bin/open', [`antipower://session/agy/${id}?profile=work`], { timeout: 5000, maxBuffer: 65536 }],
    ['/usr/bin/open', ['antipower://plugins'], { timeout: 5000, maxBuffer: 65536 }],
  ]);
});

function mountPanel(state, { bridge, callSidecarApi } = {}) {
  const panel = { subscriptions: 0 };
  const link = {
    setAttribute(name, value) { this[name] = value; },
    getAttribute(name) { return this[name]; },
    removeAttribute(name) { delete this[name]; },
    addEventListener(_, callback) { panel.click = callback; },
    removeEventListener(_, callback) { assert.equal(panel.click, callback); delete panel.click; },
    remove() { this.removed = true; },
  };
  runInNewContext(panelScript, {
    shellEl: { querySelector: selector => selector === '.session-right' ? { insertBefore() {} } : null },
    document: { createElement: () => link },
    telemetryStore: {
      getState: () => state,
      subscribe(_, sync) {
        panel.sync = sync;
        panel.subscriptions++;
        return () => panel.subscriptions--;
      },
    },
    getWindowBridgeConfig: () => bridge,
    onCleanup: cleanup => { panel.cleanup = cleanup; },
    window: { sidecar: { fetch() {} } },
    callSidecarApi,
  });
  panel.link = link;
  return panel;
}

test('unexpected session source and malformed profile fall back to the plugins link', () => {
  const id = '10000000-0000-4000-8000-000000000001';
  const row = { cascadeId: id, appSource: 'constructor' };
  const panel = mountPanel({ selectedConversationId: id, telemetry: { conversations: [row] } });
  assert.equal(panel.link.href, 'antipower://plugins');
  row.appSource = 'cli';
  for (const profile of ['\ud800', 'bad\x7fprofile']) {
    row.profile = profile;
    panel.sync();
    assert.equal(panel.link.href, 'antipower://plugins');
  }
  row.profile = 'my profile';
  panel.sync();
  assert.equal(panel.link.href, `antipower://session/agy/${id}?profile=my%20profile`);
});

test('only the active local VS Code chat receives a session link', () => {
  const id = '10000000-0000-4000-8000-000000000001';
  const other = '10000000-0000-4000-8000-000000000002';
  const state = {
    hostRouteConversationId: id,
    telemetry: { conversations: [id, other].map(cascadeId => ({ cascadeId, appSource: 'ide' })) },
  };
  const bridge = { endpointId: 'local', isVsCodeHost: true, forceTopbarMode: false };
  const { link, sync } = mountPanel(state, { bridge });
  const sessionUrl = `antipower://session/vscode/${id}`;
  assert.equal(link.href, sessionUrl);
  state.selectedConversationId = other;
  sync();
  assert.equal(link.href, 'antipower://plugins');
  state.selectedConversationId = id;
  bridge.forceTopbarMode = true;
  sync();
  assert.equal(link.href, 'antipower://plugins');

  bridge.forceTopbarMode = false;
  const localEndpoint = { id: 'remote:vscode-local-http-50001', isRemote: false };
  bridge.endpointId = localEndpoint.id;
  state.telemetry.endpoint = localEndpoint;
  sync();
  assert.equal(link.hidden, false);
  assert.equal(link.href, sessionUrl);
  bridge.endpointId = 'remote:ssh';
  for (const endpoint of [localEndpoint, { id: bridge.endpointId, isRemote: true }]) {
    state.telemetry.endpoint = endpoint;
    sync();
    assert.equal(link.hidden, true);
    assert.equal(link.href, undefined);
  }
});

test('panel teardown releases the link and ignores a late navigation failure', async () => {
  let reject;
  const panel = mountPanel({}, { callSidecarApi: () => new Promise((_, fail) => { reject = fail; }) });
  const click = panel.click({ preventDefault() {} });
  panel.cleanup();
  panel.cleanup();
  reject(Error('late'));
  await click;
  assert.equal(panel.subscriptions, 0);
  assert.equal(panel.click, undefined);
  assert.equal(panel.link.removed, true);
  assert.equal(panel.link.textContent, 'Anti-Power');
});

test('panel link formats non-Error sidecar rejections without throwing', async () => {
  let failure;
  const panel = mountPanel({}, { callSidecarApi: () => Promise.reject(failure) });
  for (const reason of [null, 'sidecar offline']) {
    failure = reason;
    await panel.click({ preventDefault() {} });
    assert.equal(panel.link.textContent, `Anti-Power · ${reason}`);
  }
});
