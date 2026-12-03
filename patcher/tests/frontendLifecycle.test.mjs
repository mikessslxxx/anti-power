import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import ts from 'typescript';
import * as Vue from 'vue';
import { compileScript, parse } from 'vue/compiler-sfc';
import * as fileLink from '../src/fileLink.ts';
import * as navigation from '../src/navigation.ts';
import * as sessionTree from '../src/sessionTree.ts';

const noop = () => {};
const stub = { render: () => null };
const renderer = Vue.createRenderer({
  createComment: () => ({}),
  insert: noop,
  remove: noop,
  parentNode: () => null,
  nextSibling: () => null,
});

// Mount the compiled setup with Vue's real scheduler and simulated native APIs
function mount(t, file, { props = {}, modules = {}, globals = {}, render = noop } = {}) {
  const source = readFileSync(new URL('../src/' + file, import.meta.url), 'utf8');
  const { descriptor } = parse(source, { filename: file });
  const script = compileScript(descriptor, { id: file }).content;
  const { outputText } = ts.transpileModule(script, {
    compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2020 },
  });
  const imports = {
    vue: Vue,
    'vue-i18n': { useI18n: () => ({ t: key => key, locale: Vue.ref('en-US') }) },
    '../sessionTree': sessionTree,
    './navigation': navigation,
    ...modules,
  };
  const requireMock = name => {
    if (Object.hasOwn(imports, name)) return imports[name];
    if (name.endsWith('.vue') || name.endsWith('.png')) return { default: stub };
    assert.fail('Missing test mock for ' + name);
  };
  const bindings = {
    localStorage: { getItem: () => null, setItem: noop },
    document: { documentElement: { dataset: {} }, addEventListener: noop, removeEventListener: noop },
    ...globals,
  };
  const exports = {};
  new Function('require', 'exports', ...Object.keys(bindings), outputText)(
    requireMock, exports, ...Object.values(bindings),
  );
  const component = exports.default;
  const inputs = Vue.reactive({ ...props });
  let state;
  component.render = function () {
    state = Vue.getCurrentInstance().setupState;
    render(state);
    return null;
  };
  const app = renderer.createApp({ render: () => Vue.h(component, { ...inputs }) });
  app.mount({});
  let mounted = true;
  const unmount = () => {
    if (mounted) app.unmount();
    mounted = false;
  };
  t.after(unmount);
  return { state, inputs, unmount };
}

const settled = () => new Promise(resolve => setImmediate(resolve));
const session = (id, subagent = null) => ({
  sessionId: id,
  providerId: 'antigravity',
  origin: 'antigravity',
  sourcePath: '/synthetic/conversations/' + id + '.db',
  subagent,
  indexOnly: false,
  lastActiveAt: null,
});
const inventory = (sessions = [], recovery = {}) => ({
  sessions, magpieStoreAvailable: false, orphanHubs: [], orphanHubStopSupported: false,
  warnings: [], ccSwitchVerificationPending: false, usageMonitorCleanupPending: false,
  ...recovery,
});
const target = id => ({ kind: 'session', provider: 'antigravity', profile: null, id });

const cliSession = (id, profile) => ({
  ...session(id),
  providerId: 'agy',
  origin: 'agy',
  sourcePath: `C:\\synthetic\\.cc-switch\\agy\\${profile}\\antigravity-cli\\conversations\\${id}.db`,
});

function viewer(t, commands, ask = async () => true) {
  const handlers = { client_versions: () => ({}), get_export_directory: () => null, ...commands };
  return mount(t, 'components/SessionViewer.vue', {
    props: { active: true },
    modules: {
      '@tauri-apps/api/core': { invoke: async (name, args) => {
        assert.ok(Object.hasOwn(handlers, name), 'Unexpected command ' + name);
        return handlers[name](args);
      } },
      '@tauri-apps/plugin-dialog': { ask },
    },
  });
}

test('a deep link received during a scan gets a fresh snapshot, using the newest link', async t => {
  const first = Promise.withResolvers();
  const second = Promise.withResolvers();
  const responses = [first.promise, second.promise];
  const scan = t.mock.fn(() => responses.shift());
  const load = t.mock.fn(() => []);
  const { state } = viewer(t, { scan_sessions: scan, load_session_messages: load });
  state.openSession(target('old'));
  state.openSession(target('new'));
  first.resolve(inventory([session('old')]));
  await settled();
  assert.equal(scan.mock.callCount(), 2);
  assert.equal(load.mock.callCount(), 0);
  second.resolve(inventory([session('old'), session('new')]));
  await settled();
  assert.equal(state.selectedSession.sessionId, 'new');
  assert.equal(load.mock.calls[0].arguments[0].sourcePath, session('new').sourcePath);
});

test('a cancelled deep link stays cancelled when a scan completes', async t => {
  const scan = Promise.withResolvers();
  const { state } = viewer(t, { scan_sessions: () => scan.promise });
  state.openSession(target('linked'));
  state.cancelPendingSession();
  scan.resolve(inventory([session('linked')]));
  await settled();
  assert.equal(state.selectedSession, null);
  assert.equal(state.searchQuery, '');
});

test('a CLI profile link exposes only that profile’s copy, including when it is missing', async t => {
  const wanted = cliSession('COPY', 'work space');
  const other = cliSession('copy', 'personal');
  const posix = { ...other, sourcePath: '/synthetic/.cc-switch/agy/a\\.cc-switch\\agy\\work space/antigravity-cli/conversations/copy.db' };
  const desktop = session('copy');
  const load = t.mock.fn(() => []);
  const { state } = viewer(t, {
    scan_sessions: () => inventory([wanted, other, posix, desktop]), load_session_messages: load,
  });
  await settled();
  const link = { ...target('copy'), provider: 'agy', profile: 'work space' };
  state.openSession(link);
  await settled();
  assert.equal(state.selectedSession.sourcePath, wanted.sourcePath);
  assert.deepEqual(state.filteredSessions, [wanted]);
  assert.deepEqual(load.mock.calls[0].arguments, [{ providerId: 'agy', sourcePath: wanted.sourcePath }]);

  state.openSession({ ...link, profile: 'missing' });
  await settled();
  assert.equal(state.selectedSession, null);
  assert.deepEqual(state.filteredSessions, []);
  assert.equal(load.mock.callCount(), 1);

  state.editFilters();
  assert.deepEqual(state.filteredSessions, [wanted, other, posix]);
});

test('a failed scan for a link queued during a native action waits for manual refresh', async t => {
  const hub = { pid: 42, startedAtMicros: 1000, generation: 1 };
  const row = session('linked');
  const confirm = Promise.withResolvers();
  const initial = inventory([], { orphanHubs: [hub], orphanHubStopSupported: true });
  const scan = t.mock.fn(() => initial);
  scan.mock.mockImplementationOnce(() => { throw new Error('Synthetic scan error'); }, 1);
  scan.mock.mockImplementationOnce(() => inventory([row]), 2);
  const { state } = viewer(t, {
    scan_sessions: scan, stop_orphan_hub: () => 'stopped', load_session_messages: () => [],
  }, () => confirm.promise);
  await settled();
  const stopping = state.stopOrphanHub(hub);
  state.openSession(target('linked'));
  assert.equal(scan.mock.callCount(), 1);
  confirm.resolve(true);
  await stopping;
  assert.equal(scan.mock.callCount(), 2);
  assert.equal(state.scanError, 'Synthetic scan error');
  assert.equal(state.selectedSession, null);

  await state.refreshSessions();
  assert.equal(scan.mock.callCount(), 3);
  assert.equal(state.selectedSession.sessionId, 'linked');
});

test('switching sessions ignores a late transcript error from the previous selection', async t => {
  const first = session('first');
  const second = session('second');
  const slow = Promise.withResolvers();
  const messages = [{ role: 'user', content: 'Synthetic prompt', ts: null }];
  const { state } = viewer(t, {
    scan_sessions: () => inventory([first, second]),
    load_session_messages: ({ sourcePath }) => sourcePath === first.sourcePath ? slow.promise : messages,
  });
  await settled();
  state.openSessionRow(first);
  state.openSessionRow(second);
  await settled();
  slow.reject('Old transcript error');
  await settled();
  assert.equal(state.selectedSession.sessionId, 'second');
  assert.deepEqual(state.messages, messages);
  assert.equal(state.messageError, '');
  assert.equal(state.isLoadingMessages, false);
});

test('a refresh rebinds selected metadata without restarting a transcript opened during the scan', async t => {
  const row = session('selected');
  const scan = Promise.withResolvers();
  const transcript = Promise.withResolvers();
  const load = t.mock.fn(() => transcript.promise);
  const scanSessions = t.mock.fn(() => scan.promise);
  scanSessions.mock.mockImplementationOnce(() => inventory([row]));
  const { state } = viewer(t, { scan_sessions: scanSessions, load_session_messages: load });
  await settled();
  const refreshing = state.refreshSessions();
  state.openSessionRow(row);
  scan.resolve(inventory([{ ...row, title: 'Updated title' }]));
  await refreshing;
  assert.equal(state.selectedSession.title, 'Updated title');
  assert.equal(state.isLoadingMessages, true);
  assert.equal(load.mock.callCount(), 1);

  const messages = [{ role: 'assistant', content: 'Synthetic reply', ts: null }];
  transcript.resolve(messages);
  await settled();
  assert.deepEqual(state.messages, messages);
  assert.equal(state.isLoadingMessages, false);
});

test('a failed post-delete scan clears stale rows and preserves pending cleanup notices', async t => {
  const row = session('cleanup');
  const child = session('child', { parentId: row.sessionId, rootId: row.sessionId, withParent: true });
  const remaining = session('remaining');
  const responses = [
    () => inventory([row, child, remaining]),
    () => { throw new Error('Synthetic refresh error'); },
    () => inventory([remaining]),
  ];
  const scan = () => responses.shift()();
  const { state } = viewer(t, {
    scan_sessions: scan,
    preview_session_deletion: () => ({
      subagentCount: 1, matchingIndexCount: 0, orphanIndexes: [], indexWarning: null,
      cascadeWarnings: [], skippedMatching: [],
    }),
    delete_sessions: () => ({
      errors: [null], warnings: [], orphanIndexesDeleted: 0,
      ccSwitchVerificationPending: true, usageMonitorCleanupPending: true,
    }),
  });
  await settled();
  await state.deleteSessions([row], 'Synthetic confirmation');
  assert.equal(state.scanError, 'Synthetic refresh error');
  assert.equal(state.deleteResult.deleted, 1);
  assert.deepEqual(state.sessions, []);
  assert.equal(state.ccSwitchVerificationPending, true);
  assert.equal(state.usageMonitorCleanupPending, true);
  await state.refreshSessions();
  assert.deepEqual(state.sessions, [remaining]);
  assert.equal(state.ccSwitchVerificationPending, false);
  assert.equal(state.usageMonitorCleanupPending, false);
});

test('Magpie deletion receives the exact store and IDs from the confirmed preview', async t => {
  const preview = { store: '/synthetic/Magpie/antigravity-cli', ids: ['probe-one', 'probe-two'] };
  const confirmation = Promise.withResolvers();
  const ask = t.mock.fn(() => confirmation.promise);
  const remove = t.mock.fn(() => ({
    warnings: [], ccSwitchVerificationPending: false, usageMonitorCleanupPending: false,
  }));
  const { state } = viewer(t, {
    scan_sessions: () => inventory(),
    preview_magpie_probes: () => preview,
    delete_magpie_probes: remove,
  }, ask);
  await settled();
  const cleaning = state.cleanMagpieProbes();
  await settled();
  assert.equal(ask.mock.callCount(), 1);
  assert.equal(remove.mock.callCount(), 0);
  confirmation.resolve(true);
  await cleaning;
  assert.deepEqual(remove.mock.calls[0].arguments, [preview]);
});

test('an invalid live URL does not suppress the valid startup link', async t => {
  const initial = Promise.withResolvers();
  const openSession = t.mock.fn();
  const cancelPendingSession = t.mock.fn();
  const stop = t.mock.fn();
  let receive;
  const { state, unmount } = mount(t, 'App.vue', {
    modules: {
      '../package.json': { version: '1.0.0' },
      '@tauri-apps/api/core': { invoke: () => initial.promise },
      '@tauri-apps/api/event': { listen: async (_name, callback) => { receive = callback; return stop; } },
    },
    render: state => { state.viewer = { openSession, cancelPendingSession }; },
  });
  const id = '12345678-0000-0000-0000-000000000001';
  await settled();
  receive({ payload: ['antipower://unsupported'] });
  initial.resolve(['antipower://session/antigravity/' + id]);
  await settled();
  assert.deepEqual(openSession.mock.calls[0].arguments, [target(id)]);
  receive({ payload: ['antipower://session/antigravity/' + id, 'antipower://plugins'] });
  assert.equal(state.view, 'monitor');
  assert.equal(openSession.mock.callCount(), 1);
  assert.equal(cancelPendingSession.mock.callCount(), 1);
  receive({ payload: ['antipower://session/antigravity/' + id] });
  assert.equal(state.view, 'sessions');
  state.switchView('monitor');
  assert.equal(state.view, 'monitor');
  assert.equal(cancelPendingSession.mock.callCount(), 2);
  unmount();
  assert.equal(stop.mock.callCount(), 1);
});

test('the latest window state wins when resize reads resolve out of order', async t => {
  const first = Promise.withResolvers();
  const second = Promise.withResolvers();
  const responses = [first.promise, second.promise];
  const isMaximized = () => responses.shift();
  const stop = t.mock.fn();
  let resize;
  const { state, unmount } = mount(t, 'components/TitleBar.vue', {
    modules: { '@tauri-apps/api/window': { getCurrentWindow: () => ({
      onResized: async callback => { resize = callback; return stop; },
      isMaximized,
    }) } },
  });
  await settled();
  resize();
  second.resolve(true);
  await settled();
  first.resolve(false);
  await settled();
  assert.equal(state.isMaximized, true);
  unmount();
  assert.equal(stop.mock.callCount(), 1);
});

test('the maximize control updates even if the native window does not emit a resize', async t => {
  let maximized = false;
  const { state } = mount(t, 'components/TitleBar.vue', {
    modules: { '@tauri-apps/api/window': { getCurrentWindow: () => ({
      onResized: async () => noop,
      isMaximized: async () => maximized,
      toggleMaximize: async () => { maximized = !maximized; },
    }) } },
  });
  await settled();
  assert.equal(state.isMaximized, false);
  await state.toggleMaximize();
  assert.equal(state.isMaximized, true);
  await state.toggleMaximize();
  assert.equal(state.isMaximized, false);
});

test('a resize subscription resolving after unmount is immediately removed', async t => {
  const subscription = Promise.withResolvers();
  const onResized = t.mock.fn(() => subscription.promise);
  const isMaximized = t.mock.fn();
  const stop = t.mock.fn();
  const { unmount } = mount(t, 'components/TitleBar.vue', {
    modules: { '@tauri-apps/api/window': { getCurrentWindow: () => ({ onResized, isMaximized }) } },
  });
  await settled();
  assert.equal(onResized.mock.callCount(), 1);
  unmount();
  subscription.resolve(stop);
  await settled();
  assert.equal(stop.mock.callCount(), 1);
  assert.equal(isMaximized.mock.callCount(), 0);
});

test('closing About aborts its update check and ignores a late response', async t => {
  const response = Promise.withResolvers();
  let signal;
  const { state, unmount } = mount(t, 'components/AboutModal.vue', {
    props: { version: '1.0.0', githubUrl: 'https://example.invalid' },
    globals: { fetch: (_url, options) => { signal = options.signal; return response.promise; } },
  });
  const checking = state.checkUpdate();
  unmount();
  assert.equal(signal.aborted, true);
  response.resolve({ ok: true, json: async () => ({ tag_name: 'v2.0.0' }) });
  await checking;
  assert.equal(state.updateInfo, null);
});

test('the modal opens and closes through the native dialog lifecycle', t => {
  const dialog = { showModal: t.mock.fn(), close: t.mock.fn() };
  const { unmount } = mount(t, 'components/AppModal.vue', {
    props: { title: 'Synthetic dialog' },
    render: state => { state.dialog = dialog; },
  });
  assert.equal(dialog.showModal.mock.callCount(), 1);
  unmount();
  assert.equal(dialog.close.mock.callCount(), 1);
});

test('transcript feedback tracks the latest copy and discards completions after unmount', async t => {
  const copies = [Promise.withResolvers(), Promise.withResolvers(), Promise.withResolvers()];
  const responses = copies.map(copy => copy.promise);
  const writeText = () => responses.shift();
  const schedule = t.mock.fn(() => 1);
  const { state, unmount } = mount(t, 'components/SessionMessages.vue', {
    props: { messages: [], providerId: 'antigravity' },
    globals: { navigator: { clipboard: { writeText } }, setTimeout: schedule, clearTimeout: noop },
    modules: { '../markdown': {}, '../fileLink': {} },
  });
  const first = state.copy('one', 0);
  const second = state.copy('two', 1);
  copies[1].resolve();
  await second;
  copies[0].resolve();
  await first;
  assert.equal(state.copiedIdx, 1);
  const last = state.copy('three', 2);
  unmount();
  copies[2].resolve();
  await last;
  assert.equal(schedule.mock.callCount(), 1);
});

test('transcript resize updates the jump button and epoch timestamps render', t => {
  const scroller = Vue.markRaw({ scrollHeight: 500, scrollTop: 0, clientHeight: 500, scrollTo: t.mock.fn() });
  const content = Vue.markRaw({});
  const observed = new Map();
  const disconnect = t.mock.fn();
  const { state, unmount } = mount(t, 'components/SessionMessages.vue', {
    props: { messages: [{ role: 'user', content: 'Synthetic prompt', ts: 0 }], providerId: 'antigravity' },
    globals: { ResizeObserver: class {
      constructor(callback) { this.callback = callback; }
      observe(element) { observed.set(element, () => this.callback()); }
      disconnect = disconnect;
    } },
    modules: { '../markdown': {}, '../fileLink': {} },
    render: state => { state.scroller = scroller; state.transcript = content; },
  });
  assert.ok(state.items[0].time);
  assert.equal(state.showLatest, false);
  assert.ok(observed.has(scroller));
  scroller.scrollHeight = 2000;
  observed.get(content)();
  assert.equal(state.showLatest, true);
  state.scrollToLatest();
  assert.deepEqual(scroller.scrollTo.mock.calls[0].arguments, [{ top: 2000, behavior: 'smooth' }]);
  unmount();
  assert.equal(disconnect.mock.callCount(), 1);
});

test('replacing messages clears expansion and discards a pending copy from the old transcript', async t => {
  const copy = Promise.withResolvers();
  const renderMarkdown = t.mock.fn(text => `<p>${text}</p>`);
  const { state, inputs } = mount(t, 'components/SessionMessages.vue', {
    props: { messages: [{ role: 'user', content: 'a'.repeat(1000), ts: null }], providerId: 'antigravity' },
    globals: { navigator: { clipboard: { writeText: () => copy.promise } } },
    modules: { '../markdown': { renderMarkdown }, '../fileLink': {} },
  });
  assert.equal(state.isCollapsed(0), true);
  state.toggle(0);
  assert.equal(state.isCollapsed(0), false);
  const copying = state.copy(state.items[0].content, 0);

  inputs.messages = [
    { role: 'user', content: 'b'.repeat(1000), ts: null },
    { role: 'assistant', content: 'First reply', ts: Infinity },
    { role: 'model', content: 'Second reply', ts: null },
  ];
  await Vue.nextTick();
  copy.resolve();
  await copying;
  assert.equal(state.copiedIdx, null);
  assert.equal(state.isCollapsed(0), true);
  assert.deepEqual(renderMarkdown.mock.calls.map(call => call.arguments[0]), ['First reply', 'Second reply']);
  assert.deepEqual(state.items.map(item => item.first), [true, true, false]);
  assert.equal(state.items[1].time, '');
});

test('transcript clicks reveal local files and send external links to the native opener', async t => {
  t.mock.getter(navigator, 'platform', () => 'Win32');
  const revealItemInDir = t.mock.fn();
  const openUrl = t.mock.fn();
  const { state } = mount(t, 'components/SessionMessages.vue', {
    props: { messages: [], providerId: 'antigravity' },
    modules: { '../markdown': {}, '../fileLink': fileLink, '@tauri-apps/plugin-opener': { revealItemInDir, openUrl } },
  });
  const preventDefault = t.mock.fn();
  const click = (href, path) => state.onLinkClick({
    target: { closest: () => ({ dataset: { path }, getAttribute: () => href }) }, preventDefault,
  });

  await click('#', 'C:/notes/report.md');
  await click('#', '//server/share/report.md');
  await click('https://example.test/report');
  assert.equal(preventDefault.mock.callCount(), 3);
  assert.deepEqual(revealItemInDir.mock.calls.map(call => call.arguments), [['C:/notes/report.md']]);
  assert.deepEqual(openUrl.mock.calls.map(call => call.arguments), [['https://example.test/report']]);
});

test('reopening Usage Monitor during and after a change preserves the outcome', async t => {
  const patch = Promise.withResolvers();
  const before = { installedVersion: '1.0.0', foreign: false };
  const after = { ...before, installedVersion: '2.0.0' };
  const invoke = t.mock.fn(name => name === 'plugin_status' ? Promise.resolve(before) : patch.promise);
  const { state, inputs } = mount(t, 'components/UsageMonitorPage.vue', {
    props: { active: false },
    modules: { '@tauri-apps/api/core': { invoke }, '@tauri-apps/plugin-dialog': {} },
  });
  await settled();
  const change = state.refreshLinks();
  inputs.active = true;
  await state.refreshStatus();
  await settled();
  assert.deepEqual(invoke.mock.calls.map(call => call.arguments[0]), ['plugin_status', 'refresh_plugin_links']);
  inputs.active = false;
  patch.resolve(after);
  await change;
  await settled();
  assert.equal(state.status.installedVersion, '2.0.0');
  inputs.active = true;
  await settled();
  assert.equal(state.message, 'pluginModal.linksRefreshed');
});

test('a failed Usage Monitor change rereads status while keeping the action error', async t => {
  const status = t.mock.fn(() => ({ installedVersion: '1.0.0', foreign: false }));
  status.mock.mockImplementationOnce(() => ({ installedVersion: null, foreign: false }), 1);
  const { state } = mount(t, 'components/UsageMonitorPage.vue', {
    props: { active: true },
    modules: {
      '@tauri-apps/api/core': { invoke: async name => {
        if (name === 'plugin_status') return status();
        assert.equal(name, 'refresh_plugin_links');
        throw new Error('Synthetic update error');
      } },
      '@tauri-apps/plugin-dialog': {},
    },
  });
  await settled();
  await state.refreshLinks();
  assert.equal(status.mock.callCount(), 2);
  assert.equal(state.status.installedVersion, null);
  assert.equal(state.message, 'Error: Synthetic update error');
  assert.equal(state.messageIsError, true);
  assert.equal(state.busy, false);
});
