import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import ts from 'typescript';
import * as Vue from 'vue';
import { compileScript, parse } from 'vue/compiler-sfc';

const noop = () => {};
const stub = { render: () => null };
const settled = () => new Promise(resolve => setImmediate(resolve));
const callArgs = mock => mock.mock.calls.map(call => call.arguments);
const renderer = Vue.createRenderer({
  createComment: () => ({}),
  insert: noop,
  remove: noop,
  parentNode: () => null,
  nextSibling: () => null,
});

const scripts = new Map();
function setupScript(file) {
  if (!scripts.has(file)) {
    const source = readFileSync(new URL('../src/' + file, import.meta.url), 'utf8');
    const script = file.endsWith('.vue')
      ? compileScript(parse(source, { filename: file }).descriptor, { id: file }).content
      : source;
    const { outputText } = ts.transpileModule(script, {
      compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2020 },
    });
    scripts.set(file, outputText);
  }
  return scripts.get(file);
}

// Mount the compiled setup with Vue's real scheduler and simulated native APIs
function mount(t, file, { props, commands = {}, ask, modules, globals, render } = {}) {
  const imports = {
    vue: Vue,
    'vue-i18n': { useI18n: () => ({ t: key => key, locale: Vue.ref('en-US') }) },
    '@tauri-apps/api/core': { Channel: class {}, invoke: async (name, args) => {
      assert.ok(Object.hasOwn(commands, name), 'Unexpected command ' + name);
      return commands[name](args);
    } },
    '@tauri-apps/plugin-dialog': { ask },
    '@tauri-apps/plugin-opener': {},
    '../markdown': {},
    '../package.json': { version: '1.0.0' },
    ...modules,
  };
  const requireMock = name => {
    if (Object.hasOwn(imports, name)) return imports[name];
    if (name.endsWith('.vue') || name.endsWith('.png')) return { default: stub };
    if (/^\.\.?\/\w+$/.test(name)) return imports[name] = load(name.split('/').at(-1) + '.ts');
    assert.fail('Missing test mock for ' + name);
  };
  const bindings = {
    localStorage: { getItem: () => null, setItem: noop },
    document: { documentElement: { dataset: {} }, addEventListener: noop, removeEventListener: noop },
    window: { matchMedia: () => ({ matches: false, addEventListener: noop, removeEventListener: noop }) },
    ...globals,
  };
  function load(path) {
    const exports = {};
    new Function('require', 'exports', ...Object.keys(bindings), setupScript(path))(
      requireMock, exports, ...Object.values(bindings),
    );
    return exports;
  }
  const component = load(file).default;
  const inputs = Vue.reactive({ ...props });
  let state;
  component.render = function () {
    state ??= Vue.getCurrentInstance().setupState;
    render?.(state);
    return null;
  };
  let app = renderer.createApp({ render: () => Vue.h(component, { ...inputs }) });
  app.mount({});
  const unmount = () => {
    app?.unmount();
    app = null;
  };
  t.after(unmount);
  return { state, inputs, unmount };
}

const session = (id, subagent = null) => ({
  sessionId: id,
  providerId: 'antigravity',
  origin: 'antigravity',
  sourcePath: '/synthetic/conversations/' + id + '.db',
  forkParentId: null,
  subagent,
  indexOnly: false,
  emptySession: false,
  backgroundRequest: false,
  lastActiveAt: null,
});
const noPendingCleanup = {
  warnings: [], ccSwitchVerificationPending: false, usageMonitorCleanupPending: false, cockpitCleanupPending: false,
};
const inventory = (sessions = [], overrides) => ({
  sessions, externalApps: [], magpieStoreAvailable: false, orphanHubs: [], orphanHubStopSupported: false,
  ...noPendingCleanup, ...overrides,
});
const target = id => ({ kind: 'session', provider: 'antigravity', profile: null, id });

const cliSession = (id, profile) => ({
  ...session(id),
  providerId: 'agy',
  origin: 'agy',
  sourcePath: `C:\\synthetic\\.cc-switch\\agy\\${profile}\\antigravity-cli\\conversations\\${id}.db`,
});

const emptyPreview = () => ({
  subagentCount: 0, matchingIndexCount: 0, matchingIndexes: [], orphanIndexes: [], indexWarning: null,
  skippedMatching: [], cascadeWarnings: [],
});

function viewer(t, commands, ask = async () => true, localStorage) {
  return mount(t, 'components/SessionViewer.vue', {
    props: { active: true },
    globals: localStorage && { localStorage },
    commands: { scan_sessions: () => inventory(), client_versions: () => ({}), get_export_directory: () => null, ...commands },
    ask,
  });
}

async function scannedViewer(t, ...args) {
  const { state } = viewer(t, ...args);
  await settled();
  return state;
}

function titleBar(t, window) {
  return mount(t, 'components/TitleBar.vue', {
    modules: { '@tauri-apps/api/window': { getCurrentWindow: () => window } },
  });
}

function transcript(t, { messages = [], ...options } = {}) {
  return mount(t, 'components/SessionMessages.vue', { props: { messages, providerId: 'antigravity' }, ...options });
}

async function guard(t, { status = 'readOnly', large = [], ask, props } = {}) {
  const read = t.mock.fn(() => status);
  const change = t.mock.fn(({ mode }) => mode);
  const scan = t.mock.fn(() => ({ large }));
  const page = mount(t, 'components/TaskLogGuard.vue', {
    props: { active: true, ...props },
    commands: { log_guard_status: read, set_log_guard: change, scan_task_logs: scan },
    ask,
  });
  await settled();
  return { ...page, read, scan, change };
}

test('guard reads status at startup and scans only on visits or refresh', async t => {
  const find = t.mock.fn();
  const { state, inputs, read, scan } = await guard(t, {
    props: { active: false, onFind: find },
  });
  assert.equal(scan.mock.callCount(), 0);
  assert.equal(state.status, 'readOnly');
  read.mock.mockImplementation(() => 'gentle');
  inputs.active = true;
  await settled();
  assert.equal(scan.mock.callCount(), 1);
  assert.equal(state.status, 'gentle');
  state.findSession('.gemini/antigravity/brain/ABC/.system_generated/tasks/task-1.log');
  assert.deepEqual(callArgs(find), [['abc']]);
  inputs.active = false;
  await settled();
  assert.equal(scan.mock.callCount(), 1);
  inputs.active = true;
  await settled();
  state.refresh();
  await settled();
  assert.equal(scan.mock.callCount(), 3);
  assert.equal(read.mock.callCount(), 4);
});

test('guard scans are read-only and duplicate installs are ignored', async t => {
  const pending = Promise.withResolvers();
  const { state, change, scan } = await guard(t, { large: [{ changed: true }] });
  change.mock.mockImplementationOnce(() => pending.promise);
  assert.equal(state.changed, true);
  assert.equal(change.mock.callCount(), 0);
  const install = state.plugin('gentle');
  await state.plugin('gentle');
  pending.resolve('gentle');
  await install;
  assert.equal(state.status, 'gentle');
  await state.plugin('readOnly');
  assert.deepEqual(callArgs(change), [
    [{ expected: 'readOnly', mode: 'gentle' }], [{ expected: 'gentle', mode: 'readOnly' }],
  ]);
  assert.equal(state.removed, true);
  assert.equal(scan.mock.callCount(), 1);
});

test('guard preserves conflicts and clears failed scans', async t => {
  const { state, change, scan } = await guard(t, { status: 'conflict' });
  scan.mock.mockImplementation(() => { throw new Error('unavailable'); });
  assert.equal(state.changed, false);
  await state.plugin('gentle');
  assert.equal(change.mock.callCount(), 0);
  await state.scan();
  assert.equal(state.report, undefined);
  assert.match(state.scanError, /unavailable/);
});

test('strict mode requires confirmation and can be switched off', async t => {
  const ask = t.mock.fn(async () => true);
  ask.mock.mockImplementationOnce(async () => false);
  const { state, change } = await guard(t, { status: 'gentle', ask });
  await state.plugin('strict');
  assert.equal(state.status, 'gentle');
  assert.equal(change.mock.callCount(), 0);
  await state.plugin('strict');
  assert.equal(state.status, 'strict');
  await state.plugin('gentle');
  assert.equal(state.status, 'gentle');
  assert.equal(ask.mock.callCount(), 2);
  assert.deepEqual(callArgs(change), [
    [{ expected: 'gentle', mode: 'strict' }], [{ expected: 'strict', mode: 'gentle' }],
  ]);
});

test('guard leaves legacy installs untouched after unmount', async t => {
  const approval = Promise.withResolvers();
  const { state, change, unmount } = await guard(t, { status: 'legacy', ask: () => approval.promise });
  assert.equal(state.status, 'legacy');
  assert.equal(change.mock.callCount(), 0);
  const action = state.plugin('strict');
  unmount();
  approval.resolve(true);
  await action;
  assert.equal(change.mock.callCount(), 0);
});

test('a deep link received during a scan gets a fresh snapshot, using the newest link', async t => {
  const first = Promise.withResolvers();
  const second = Promise.withResolvers();
  const scan = t.mock.fn(() => second.promise);
  scan.mock.mockImplementationOnce(() => first.promise);
  const load = t.mock.fn(() => []);
  const newest = session('new');
  const { state } = viewer(t, { scan_sessions: scan, load_session_messages: load });
  state.openSession(target('old'));
  state.openSession(target('new'));
  first.resolve(inventory([session('old')]));
  await settled();
  assert.equal(scan.mock.callCount(), 2);
  assert.equal(load.mock.callCount(), 0);
  second.resolve(inventory([session('old'), newest]));
  await settled();
  assert.equal(state.selectedSession.sessionId, 'new');
  assert.deepEqual(callArgs(load), [[{ providerId: 'antigravity', sourcePath: newest.sourcePath }]]);
});

test('a canceled deep link stays canceled when a scan completes', async t => {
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
  const load = t.mock.fn(() => []);
  const state = await scannedViewer(t, {
    scan_sessions: () => inventory([wanted, other, posix, session('copy')]),
    load_session_messages: load,
  });
  const link = { ...target('copy'), provider: 'agy', profile: 'work space' };
  state.openSession(link);
  await settled();
  assert.equal(state.selectedSession.sourcePath, wanted.sourcePath);
  assert.deepEqual(state.filteredSessions, [wanted]);
  assert.deepEqual(callArgs(load), [[{ providerId: 'agy', sourcePath: wanted.sourcePath }]]);

  state.openSession({ ...link, profile: 'missing' });
  await settled();
  assert.equal(state.selectedSession, null);
  assert.deepEqual(state.filteredSessions, []);
  assert.equal(load.mock.callCount(), 1);

  state.editFilters();
  assert.deepEqual(state.filteredSessions, [wanted, other, posix]);
});

test('fork navigation distinguishes same-title sources without a separate filter', async t => {
  const original = { ...session('source'), title: 'Draft' };
  const other = { ...session('other'), title: 'Draft' };
  const fork = { ...session('fork'), forkParentId: 'source' };
  const scan = t.mock.fn(() => inventory([original, other]));
  scan.mock.mockImplementationOnce(() => inventory([fork, other, original]));
  const state = await scannedViewer(t, { scan_sessions: scan, load_session_messages: () => [] });
  assert.equal(state.originOptions.some(o => o.value === 'forks'), false);
  state.searchQuery = fork.sessionId;
  assert.deepEqual(state.filteredSessions, [fork]);
  state.openSessionRow(state.filteredSessions[0]);
  assert.equal(state.sessionOwner.session.sessionId, original.sessionId);
  state.openSessionRow(state.sessionOwner.session);
  assert.equal(state.selectedSession.sessionId, original.sessionId);
  assert.deepEqual(state.sessionForks, [fork]);
  assert.deepEqual(state.agentChildren, []);
  state.openSessionRow(state.sessionForks[0]);
  assert.equal(state.selectedSession.sessionId, fork.sessionId);
  state.searchQuery = '';
  state.filterOrigin = '';
  await state.refreshSessions();
  assert.equal(state.filterOrigin, '');
  assert.equal(state.selectedSession, null);
  assert.deepEqual(state.filteredSessions, [original, other]);
});

test('checks follow the same store and path across scans and exclude search context', async t => {
  const parent = session('parent');
  const child = session('child', { parentId: 'parent', rootId: 'parent', withParent: true });
  const updated = { ...child, title: 'Updated' };
  let rows = [child, cliSession('child', 'work')];
  const state = await scannedViewer(t, { scan_sessions: () => inventory(rows) });
  state.toggleAllChecked();
  assert.equal(state.isAllChecked, true);
  rows = [parent, updated];
  await state.refreshSessions();
  assert.equal(state.isAllChecked, false);
  assert.equal(state.checkedCount, 1);
  assert.deepEqual(state.checkedRows, [updated]);
  state.searchQuery = 'child';
  assert.equal(state.checkedCount, 0);
  assert.equal(state.families[0].root.sessionId, parent.sessionId);
  state.toggleCheck(state.sessionKey(child));
  assert.equal(state.isAllChecked, true);
  assert.deepEqual(state.deletableRows, [updated]);
  state.toggleCheck(state.sessionKey(child));
  assert.equal(state.isAllChecked, false);
  assert.deepEqual(state.deletableRows, []);
});

test('batch Markdown exports the checked copies in order, independent of the open transcript', async t => {
  const app = { ...session('same'), title: 'Shared  title' };
  const cli = { ...cliSession('same', 'work'), title: 'Shared title' };
  const unchecked = session('open');
  const first = Promise.withResolvers();
  const transcript = content => [{ role: 'user', content, ts: 0 }];
  const load = t.mock.fn(({ sourcePath }) => sourcePath === app.sourcePath
    ? first.promise : transcript(sourcePath === cli.sourcePath ? 'CLI text' : 'Viewer text'));
  const save = t.mock.fn(() => '/exports/result.md');
  const state = await scannedViewer(t, {
    scan_sessions: () => inventory([app, cli, unchecked]),
    load_session_messages: load, export_session_markdown: save,
  });
  for (const row of [app, cli]) state.toggleCheck(state.sessionKey(row));
  const exporting = state.batchExport('md');
  assert.equal(state.actionsBusy, true);
  assert.equal(state.batchProgress.current, 1);
  assert.equal(load.mock.callCount(), 1);
  await state.batchExport('zip');
  await state.deleteSessions([app], 'Never reached');
  assert.equal(state.confirmationError, '');
  await state.selectSession(unchecked);
  state.searchQuery = 'open';
  first.resolve(transcript('App text'));
  await exporting;
  assert.equal(state.actionsBusy, false);
  assert.deepEqual(state.messages, transcript('Viewer text'));
  assert.equal(state.batchResult.saved, 2);
  const [[a], [b]] = callArgs(save);
  assert.equal(a.title, 'Shared title');
  assert.equal(b.title, a.title);
  assert.match(a.markdown, /1970-01-01T00:00:00.000Z\n\nApp text\n$/);
  assert.match(b.markdown, /CLI text\n$/);
  assert.deepEqual(callArgs(load).at(-1), [{ providerId: 'agy', sourcePath: cli.sourcePath }]);
  await state.refreshSessions();
  assert.equal(state.batchResult, null);
});

test('batch Markdown skips empty sessions and indexes and continues after read and write failures', async t => {
  const rows = ['index', 'empty', 'unreadable', 'bad', 'good'].map(id => session(id));
  rows[0].indexOnly = true;
  const load = t.mock.fn(({ sourcePath }) => {
    if (sourcePath === rows[1].sourcePath) return [];
    if (sourcePath === rows[2].sourcePath) throw new Error('Read failed');
    return [{ role: 'assistant', content: 'Hello', ts: null }];
  });
  const save = t.mock.fn(({ title }) => {
    if (title === 'bad') throw new Error('Write failed');
    return '/exports/good.md';
  });
  const state = await scannedViewer(t, {
    scan_sessions: () => inventory(rows), load_session_messages: load, export_session_markdown: save,
  });
  state.hideAuxiliary = false;
  state.toggleCheck(state.sessionKey(rows[0]));
  assert.equal(state.canBatchExport, false);
  await state.batchExport('md');
  assert.equal(load.mock.callCount(), 0);
  state.toggleAllChecked();
  await state.batchExport('md');
  assert.equal(load.mock.callCount(), 4);
  assert.equal(save.mock.callCount(), 2);
  assert.equal(state.batchResult.firstPath, '/exports/good.md');
  assert.equal(state.batchResult.saved, 1);
  assert.equal(state.batchResult.failed, 2);
  assert.deepEqual(state.batchResult.issues.map(issue => issue.name), ['index', 'empty', 'unreadable', 'bad']);
  assert.equal(state.checkedCount, rows.length);
});

test('batch ZIP uses the configured destination and exports only checked full sessions without reading messages', async t => {
  const rows = [session('app'), { ...session('index'), indexOnly: true }, cliSession('cli', 'work')];
  const configure = t.mock.fn(() => ({ path: '/custom', custom: true }));
  const save = t.mock.fn(({ title }) => '/custom/' + title + '.zip');
  const load = t.mock.fn();
  const state = await scannedViewer(t, {
    scan_sessions: () => inventory(rows), configure_export_directory: configure,
    load_session_messages: load, export_session_archive: save,
  });
  state.hideAuxiliary = false;
  state.toggleAllChecked();
  await state.batchExport('folder');
  assert.deepEqual(callArgs(configure), [[{ restoreDefault: false }]]);
  assert.equal(state.exportDirectory.path, '/custom');
  assert.equal(save.mock.callCount(), 0);
  await state.batchExport('zip');
  assert.equal(load.mock.callCount(), 0);
  assert.deepEqual(callArgs(save), [rows[0], rows[2]].map(row => [{
    title: row.sessionId, providerId: row.providerId, sourcePath: row.sourcePath,
  }]));
  assert.equal(state.batchResult.saved, 2);
  assert.equal(state.batchResult.issues.length, 1);
  assert.equal(state.batchResult.firstPath, '/custom/app.zip');
});

test('canceling a batch finishes the active archive and resumes queued navigation', async t => {
  const rows = [session('one'), session('two')];
  const pending = Promise.withResolvers();
  const save = t.mock.fn(() => pending.promise);
  const scan = t.mock.fn(() => inventory(rows));
  const state = await scannedViewer(t, { scan_sessions: scan, export_session_archive: save, load_session_messages: () => [] });
  state.toggleAllChecked();
  const exporting = state.batchExport('zip');
  state.openSession(target('two'));
  assert.equal(scan.mock.callCount(), 1);
  state.batchProgress.canceled = true;
  pending.resolve('/exports/one.zip');
  await exporting;
  await settled();
  assert.equal(save.mock.callCount(), 1);
  assert.equal(state.batchResult.saved, 1);
  assert.equal(state.batchResult.remaining, 1);
  assert.equal(state.selectedSession.sessionId, 'two');
  assert.equal(state.actionsBusy, false);
});

test('single export still uses the displayed transcript and supports folder changes', async t => {
  const row = session('single');
  const load = t.mock.fn(() => [{ role: 'user', content: 'Displayed', ts: null }]);
  const save = t.mock.fn(() => '/default/single.md');
  const configure = t.mock.fn(() => ({ path: '/default', custom: false }));
  const state = await scannedViewer(t, {
    scan_sessions: () => inventory([row]), load_session_messages: load,
    export_session_markdown: save, configure_export_directory: configure,
  });
  await state.selectSession(row);
  await state.exportSession('downloads');
  assert.deepEqual(callArgs(configure), [[{ restoreDefault: true }]]);
  await state.exportSession('md');
  assert.equal(load.mock.callCount(), 1);
  assert.match(callArgs(save)[0][0].markdown, /Displayed/);
  assert.equal(state.exportPath, '/default/single.md');
  assert.equal(state.batchResult, null);
});

test('a failed scan for a link queued during a native action waits for manual refresh', async t => {
  const hub = { pid: 42, startedAtMicros: 1000, generation: 1 };
  const confirm = Promise.withResolvers();
  const scan = t.mock.fn(() => inventory([session('linked')]));
  scan.mock.mockImplementationOnce(() => inventory([], { orphanHubs: [hub], orphanHubStopSupported: true }));
  scan.mock.mockImplementationOnce(() => { throw new Error('Synthetic scan error'); }, 1);
  const state = await scannedViewer(t, {
    scan_sessions: scan, stop_orphan_hub: () => 'stopped', load_session_messages: () => [],
  }, () => confirm.promise);
  const stopping = state.stopOrphanHub(hub);
  state.openSession(target('linked'));
  assert.equal(scan.mock.callCount(), 1);
  confirm.resolve(true);
  await stopping;
  assert.equal(scan.mock.callCount(), 2);
  assert.equal(state.scanError, 'Synthetic scan error');
  assert.equal(state.hubFeedback.error, false);
  assert.equal(state.selectedSession, null);

  await state.refreshSessions();
  assert.equal(state.hubFeedback, null);
  assert.equal(scan.mock.callCount(), 3);
  assert.equal(state.selectedSession.sessionId, 'linked');
});

test('manual refresh clears past actions but keeps current scan notices', async t => {
  const hub = { pid: 42, startedAtMicros: 1000, generation: 1 };
  const notices = {
    orphanHubs: [hub], orphanHubStopSupported: true, magpieStoreAvailable: true,
    warnings: ['Pending recovery'], ccSwitchVerificationPending: true, usageMonitorCleanupPending: true,
  };
  const preview = t.mock.fn(() => []);
  preview.mock.mockImplementationOnce(() => [{ store: '/synthetic', ids: ['probe'] }]);
  const state = await scannedViewer(t, {
    scan_sessions: () => inventory([], notices),
    preview_magpie_probes: preview, delete_magpie_probes: () => noPendingCleanup,
    stop_orphan_hub: () => 'connected',
  });
  await state.cleanMagpieProbes();
  await state.cleanMagpieProbes();
  await state.stopOrphanHub(hub);
  assert.equal(state.deleteResult.deleted, 1);
  assert.equal(state.magpieFeedback.error, false);
  assert.equal(state.hubFeedback.error, true);

  await state.refreshSessions();
  assert.equal(state.deleteResult, null);
  assert.equal(state.magpieFeedback, null);
  assert.equal(state.hubFeedback, null);
  assert.deepEqual(state.scanStatus.warnings, notices.warnings);
  assert.deepEqual(state.scanStatus.orphanHubs, [hub]);
  assert.equal(state.scanStatus.ccSwitchVerificationPending, true);
  assert.equal(state.scanStatus.usageMonitorCleanupPending, true);
});

test('a new scan error replaces a stale confirmation error on manual refresh', async t => {
  const scan = t.mock.fn(() => { throw new Error('Scan failed'); });
  scan.mock.mockImplementationOnce(() => inventory());
  const state = await scannedViewer(t, {
    scan_sessions: scan,
    preview_session_deletion: () => { throw new Error('Preview failed'); },
  });
  await state.deleteSessions([session('one')], 'Confirm');
  assert.equal(state.confirmationError, 'Preview failed');
  await state.refreshSessions();
  assert.equal(state.confirmationError, '');
  assert.equal(state.scanError, 'Scan failed');
});

test('switching sessions ignores a late transcript error from the previous selection', async t => {
  const first = session('first');
  const second = session('second');
  const slow = Promise.withResolvers();
  const messages = [{ role: 'user', content: 'Synthetic prompt', ts: null }];
  const state = await scannedViewer(t, {
    scan_sessions: () => inventory([first, second]),
    load_session_messages: ({ sourcePath }) => sourcePath === first.sourcePath ? slow.promise : messages,
  });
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
  const state = await scannedViewer(t, { scan_sessions: scanSessions, load_session_messages: load });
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
  const scan = t.mock.fn(() => inventory([remaining]));
  scan.mock.mockImplementationOnce(() => inventory([row, child, remaining]));
  scan.mock.mockImplementationOnce(() => { throw new Error('Synthetic refresh error'); }, 1);
  const state = await scannedViewer(t, {
    scan_sessions: scan,
    preview_session_deletion: () => ({ ...emptyPreview(), subagentCount: 1 }),
    delete_sessions: () => ({
      ...noPendingCleanup, errors: [null], orphanIndexesDeleted: 0,
      ccSwitchVerificationPending: true, usageMonitorCleanupPending: true,
    }),
  });
  await state.deleteSessions([row], 'Synthetic confirmation');
  assert.equal(state.scanError, 'Synthetic refresh error');
  assert.equal(state.deleteResult.deleted, 1);
  assert.deepEqual(state.sessions, []);
  assert.equal(state.scanStatus.ccSwitchVerificationPending, true);
  assert.equal(state.scanStatus.usageMonitorCleanupPending, true);
  await state.refreshSessions();
  assert.deepEqual(state.sessions, [remaining]);
  assert.equal(state.scanStatus.ccSwitchVerificationPending, false);
  assert.equal(state.scanStatus.usageMonitorCleanupPending, false);
});

test('Magpie deletion receives the exact store and IDs from the confirmed preview', async t => {
  const preview = [
    { store: '/synthetic/Magpie/one/antigravity-cli', ids: ['probe-one', 'probe-two'] },
    { store: '/synthetic/Magpie/two/antigravity-cli', ids: ['probe-one'] },
  ];
  const confirmation = Promise.withResolvers();
  const ask = t.mock.fn(() => confirmation.promise);
  const remove = t.mock.fn(() => noPendingCleanup);
  const state = await scannedViewer(t, {
    preview_magpie_probes: () => preview,
    delete_magpie_probes: remove,
  }, ask);
  const cleaning = state.cleanMagpieProbes();
  await settled();
  assert.equal(ask.mock.callCount(), 1);
  assert.equal(state.deletionPending, true);
  assert.equal(state.isDeleting, false);
  assert.equal(remove.mock.callCount(), 0);
  confirmation.resolve(true);
  await cleaning;
  assert.deepEqual(callArgs(remove), preview.map(item => [item]));
  assert.equal(state.deleteResult.deleted, 3);
  assert.equal(state.deletionPending, false);
});

test('a failed Magpie store stops cleanup and a failed rescan clears stale rows after a commit', async t => {
  const scan = t.mock.fn(() => { throw new Error('Offline'); });
  scan.mock.mockImplementationOnce(() => inventory([{ ...session('id'), providerId: 'magpie' }]));
  const remove = t.mock.fn(({ store }) => {
    if (store === '/two') throw new Error('Store changed');
    return noPendingCleanup;
  });
  const state = await scannedViewer(t, {
    scan_sessions: scan,
    preview_magpie_probes: () => ['/one', '/two', '/three'].map(store => ({ store, ids: ['id'] })),
    delete_magpie_probes: remove,
  });
  await state.cleanMagpieProbes();
  assert.equal(remove.mock.callCount(), 2);
  assert.equal(state.deleteResult.deleted, 1);
  assert.equal(state.magpieFeedback.error, true);
  assert.equal(scan.mock.callCount(), 2);
  assert.equal(state.scanError, 'Offline');
  assert.deepEqual(state.sessions, []);
});

test('only the latest client version result controls log guard visibility', async t => {
  const pending = Promise.withResolvers();
  const versions = t.mock.fn(() => { throw new Error('Unavailable'); });
  versions.mock.mockImplementationOnce(() => pending.promise);
  const current = { antigravity: '2.41.1', showLogGuard: false, logGuardError: 'Modified files' };
  versions.mock.mockImplementationOnce(() => current, 1);
  const state = await scannedViewer(t, { client_versions: versions });
  assert.equal(state.versions.showLogGuard, false);
  await state.refreshSessions();
  pending.resolve({ antigravity: '2.40.0', showLogGuard: true });
  await settled();
  assert.deepEqual(state.versions, current);
  await state.refreshSessions();
  assert.equal(state.versions.showLogGuard, true);
});

test('compact layout follows window changes until unmount', t => {
  const media = Object.assign(new EventTarget(), { matches: true });
  const { state, unmount } = mount(t, 'App.vue', {
    globals: { window: { matchMedia: () => media } },
    commands: { 'plugin:deep-link|get_current': () => null },
    modules: {
      '@tauri-apps/api/event': { listen: async () => noop },
    },
  });
  assert.equal(state.compact, true);
  media.matches = false;
  media.dispatchEvent(new Event('change'));
  assert.equal(state.compact, false);
  unmount();
  media.matches = true;
  media.dispatchEvent(new Event('change'));
  assert.equal(state.compact, false);
});

test('an invalid live URL does not suppress the valid startup link', async t => {
  const initial = Promise.withResolvers();
  const openSession = t.mock.fn();
  const cancelPendingSession = t.mock.fn();
  const stop = t.mock.fn();
  let receive;
  const { state, unmount } = mount(t, 'App.vue', {
    commands: { 'plugin:deep-link|get_current': () => initial.promise },
    modules: {
      '@tauri-apps/api/event': { listen: async (_name, callback) => { receive = callback; return stop; } },
    },
    render: state => { state.viewer ??= { openSession, cancelPendingSession, showSource: noop, versions: { showLogGuard: false } }; },
  });
  const id = '12345678-0000-0000-0000-000000000001';
  const url = 'antipower://session/antigravity/' + id;
  await settled();
  receive({ payload: ['antipower://unsupported'] });
  initial.resolve([url]);
  await settled();
  assert.deepEqual(callArgs(openSession), [[target(id)]]);
  receive({ payload: [url, 'antipower://plugins'] });
  assert.equal(state.view, 'monitor');
  assert.equal(openSession.mock.callCount(), 1);
  assert.equal(cancelPendingSession.mock.callCount(), 1);
  receive({ payload: [url] });
  assert.equal(state.view, 'sessions');
  state.switchView('guard');
  assert.equal(state.view, 'sessions');
  state.viewer.versions.showLogGuard = true;
  for (const [view, count] of [['monitor', 2], ['guard', 3]]) {
    state.switchView(view);
    assert.equal(state.view, view);
    assert.equal(cancelPendingSession.mock.callCount(), count);
  }
  state.viewer.versions.showLogGuard = false;
  assert.equal(state.view, 'sessions');
  state.viewer.versions.showLogGuard = true;
  state.switchView('guard');
  state.findLogSession(id);
  assert.equal(state.view, 'sessions');
  assert.deepEqual(callArgs(openSession).pop(), [{ ...target(id), provider: null }]);
  unmount();
  assert.equal(stop.mock.callCount(), 1);
});

test('the latest window state wins when resize reads resolve out of order', async t => {
  const first = Promise.withResolvers();
  const second = Promise.withResolvers();
  const late = Promise.withResolvers();
  const responses = [first.promise, second.promise, late.promise];
  const stop = t.mock.fn();
  let resize;
  const { state, unmount } = titleBar(t, {
    onResized: async callback => { resize = callback; return stop; },
    isMaximized: () => responses.shift(),
  });
  await settled();
  resize();
  second.resolve(true);
  await settled();
  first.resolve(false);
  await settled();
  assert.equal(state.isMaximized, true);
  resize();
  unmount();
  late.resolve(false);
  await settled();
  assert.equal(state.isMaximized, true);
  assert.equal(stop.mock.callCount(), 1);
});

test('the maximize control updates even if the native window does not emit a resize', async t => {
  let maximized = false;
  const { state } = titleBar(t, {
    onResized: async () => noop,
    isMaximized: async () => maximized,
    toggleMaximize: async () => { maximized = !maximized; },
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
  const { unmount } = titleBar(t, { onResized, isMaximized });
  await settled();
  assert.equal(onResized.mock.callCount(), 1);
  unmount();
  subscription.resolve(stop);
  await settled();
  assert.equal(stop.mock.callCount(), 1);
  assert.equal(isMaximized.mock.callCount(), 0);
});

function about(t, commands) {
  return mount(t, 'components/AboutModal.vue', {
    props: { open: false, version: '5.7.0', githubUrl: 'https://example.invalid' },
    commands,
  });
}

test('the update download survives closing About and waits for an explicit install', async t => {
  const pending = Promise.withResolvers();
  const check = t.mock.fn(() => pending.promise);
  const install = t.mock.fn();
  const { state, inputs } = about(t, { check_update: check, install_update: install });
  await settled();
  inputs.open = true;
  await settled();
  const { manual, progress } = check.mock.calls[0].arguments[0];
  assert.equal(manual, false);
  progress.onmessage(52);
  assert.deepEqual(state.update, { status: 'downloading', percent: 52 });
  inputs.open = false;
  await state.checkUpdate(true);
  assert.equal(check.mock.callCount(), 1);
  pending.resolve({ status: 'ready', version: '5.8.0' });
  await settled();
  progress.onmessage(100);
  assert.equal(state.ready, true);
  assert.equal(install.mock.callCount(), 0);
  inputs.open = inputs.busy = true;
  await settled();
  await state.install(true);
  assert.equal(install.mock.callCount(), 0);
  inputs.busy = false;
  await settled();
  await state.install(true);
  await state.install(false);
  assert.deepEqual(callArgs(install), [[{ restart: true }]]);
});

test('a rejected package cannot be installed and a retry can update without restarting', async t => {
  const check = t.mock.fn(() => ({ status: 'ready', version: '5.8.0' }));
  check.mock.mockImplementationOnce(({ progress }) => {
    progress.onmessage(null);
    throw new Error('Invalid signature');
  });
  const install = t.mock.fn(() => { throw new Error('Read-only volume'); });
  const { state } = about(t, { check_update: check, install_update: install });
  await settled();
  assert.equal(state.update.status, 'downloadFailed');
  await state.install(true);
  assert.equal(install.mock.callCount(), 0);
  await state.checkUpdate(true);
  assert.equal(check.mock.calls[1].arguments[0].manual, true);
  await state.install(false);
  assert.deepEqual(callArgs(install), [[{ restart: false }]]);
  assert.equal(state.update.status, 'installFailed');
  assert.equal(state.installing, false);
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
  const copies = new Map(['one', 'two', 'three'].map(text => [text, Promise.withResolvers()]));
  const writeText = text => copies.get(text).promise;
  const schedule = t.mock.fn(() => 1);
  const { state, unmount } = transcript(t, {
    globals: { navigator: { clipboard: { writeText } }, setTimeout: schedule, clearTimeout: noop },
  });
  const first = state.copy('one', 0);
  const second = state.copy('two', 1);
  copies.get('two').resolve();
  await second;
  copies.get('one').resolve();
  await first;
  assert.equal(state.copiedIdx, 1);
  const last = state.copy('three', 2);
  unmount();
  copies.get('three').resolve();
  await last;
  assert.equal(state.copiedIdx, null);
  assert.equal(schedule.mock.callCount(), 1);
});

test('transcript resize updates the jump button and epoch timestamps render', t => {
  const scroller = Vue.markRaw({ scrollHeight: 500, scrollTop: 0, clientHeight: 500, scrollTo: t.mock.fn() });
  const content = Vue.markRaw({});
  const observe = t.mock.fn();
  const disconnect = t.mock.fn();
  let resize;
  const { state, unmount } = transcript(t, {
    messages: [{ role: 'user', content: 'Synthetic prompt', ts: 0 }],
    globals: { ResizeObserver: class {
      constructor(callback) { resize = callback; }
      observe = observe;
      disconnect = disconnect;
    } },
    render: state => { state.scroller = scroller; state.transcript = content; },
  });
  assert.ok(state.items[0].time);
  assert.equal(state.showLatest, false);
  assert.deepEqual(callArgs(observe), [[scroller], [content]]);
  scroller.scrollHeight = 2000;
  resize();
  assert.equal(state.showLatest, true);
  state.scrollToLatest();
  assert.deepEqual(callArgs(scroller.scrollTo), [[{ top: 2000, behavior: 'smooth' }]]);
  unmount();
  assert.equal(disconnect.mock.callCount(), 1);
});

test('replacing messages clears expansion and discards a pending copy from the old transcript', async t => {
  const copy = Promise.withResolvers();
  const renderMarkdown = t.mock.fn(text => `<p>${text}</p>`);
  const { state, inputs } = transcript(t, {
    messages: [{ role: 'user', content: 'a'.repeat(1000), ts: null }],
    globals: { navigator: { clipboard: { writeText: () => copy.promise } } },
    modules: { '../markdown': { renderMarkdown } },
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
  assert.deepEqual(callArgs(renderMarkdown), [['First reply'], ['Second reply']]);
  assert.deepEqual(state.items.map(item => item.first), [true, true, false]);
  assert.equal(state.items[1].time, '');
});

test('transcript clicks reveal local files and send external links to the native opener', async t => {
  t.mock.getter(navigator, 'platform', () => 'Win32');
  const revealItemInDir = t.mock.fn(async () => {});
  const openUrl = t.mock.fn(async () => {});
  const { state } = transcript(t, {
    modules: { '@tauri-apps/plugin-opener': { revealItemInDir, openUrl } },
  });
  const preventDefault = t.mock.fn();
  const click = (href, path) => state.onLinkClick({
    target: { closest: () => ({ dataset: { path }, getAttribute: () => href }) }, preventDefault,
  });

  await click('#', 'C:/notes/report.md');
  await click('#', '//server/share/report.md');
  await click('https://example.test/report');
  assert.equal(preventDefault.mock.callCount(), 3);
  assert.deepEqual(callArgs(revealItemInDir), [['C:/notes/report.md']]);
  assert.deepEqual(callArgs(openUrl), [['https://example.test/report']]);
});

test('reopening Usage Monitor during and after a change preserves the outcome', async t => {
  const patch = Promise.withResolvers();
  let installed = { installedVersion: '1.0.0', foreign: false };
  const status = t.mock.fn(() => installed);
  const { state, inputs } = mount(t, 'components/UsageMonitorPage.vue', {
    props: { active: false },
    commands: { plugin_status: status, refresh_plugin_links: () => patch.promise },
  });
  await settled();
  const change = state.refreshLinks();
  inputs.active = true;
  await settled();
  assert.equal(status.mock.callCount(), 1);
  inputs.active = false;
  installed = { ...installed, installedVersion: '2.0.0' };
  patch.resolve(installed);
  await change;
  assert.equal(state.status.installedVersion, '2.0.0');
  inputs.active = true;
  await settled();
  assert.equal(status.mock.callCount(), 2);
  assert.equal(state.message, 'pluginModal.linksRefreshed');
});

test('only macOS warns about the separate menu bar app before plugin removal', async t => {
  for (const macosLauncher of [false, true]) {
    const ask = t.mock.fn(async () => false);
    const uninstall = t.mock.fn();
    const { state } = mount(t, 'components/UsageMonitorPage.vue', {
      props: { active: true },
      ask,
      commands: {
        plugin_status: () => ({ installedVersion: '1.6.4', macosLauncher, foreign: false }),
        uninstall_plugin: uninstall,
      },
    });
    await settled();
    await state.uninstall();
    const [[message]] = callArgs(ask);
    assert.ok(message.includes('pluginModal.uninstallConfirm'));
    assert.equal(message.includes('pluginModal.menuBarUninstall'), macosLauncher);
    assert.equal(uninstall.mock.callCount(), 0);
  }
});

test('a failed Usage Monitor change rereads status while keeping the action error', async t => {
  const status = t.mock.fn(() => ({ installedVersion: null, foreign: false }));
  status.mock.mockImplementationOnce(() => ({ installedVersion: '1.0.0', foreign: false }));
  const { state } = mount(t, 'components/UsageMonitorPage.vue', {
    props: { active: true },
    commands: {
      plugin_status: status,
      refresh_plugin_links: () => { throw new Error('Synthetic update error'); },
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

test('cleanup ignores retired preferences and confirms enabled options in menu order', async t => {
  const ask = t.mock.fn(async () => false);
  const saved = { rpcCache: true, cockpit: true, usageMonitor: true, appCache: true, ccSwitch: true };
  const state = await scannedViewer(t, {
    scan_sessions: () => inventory([session('one')]), preview_session_deletion: emptyPreview,
  }, ask, { getItem: key => key === 'anti-power-clean-options' ? JSON.stringify(saved) : null, setItem: noop });
  assert.equal(state.activeOptionCount, 5);
  state.hideAuxiliary = false;
  assert.equal(state.activeOptionCount, 4);
  state.toggleAllChecked();
  await state.batchDelete();
  const [[message]] = callArgs(ask);
  assert.deepEqual([...message.matchAll(/cleanup\.(\w+)\.confirm/g)].map(match => match[1]),
    ['appCache', 'usageMonitor', 'ccSwitch', 'cockpit']);
});

test('sidebar sources separate bridge sessions and never submit full external copies for deletion', async t => {
  const rows = [
    session('shared'),
    ...['t3code', 'magpie'].map(providerId => ({
      ...session('shared'), providerId, origin: 'agy', sourcePath: '/' + providerId + '/conversations/shared.db',
    })),
    { ...session('index'), providerId: 't3code', origin: 'unknown', indexOnly: true },
  ];
  const preview = t.mock.fn(emptyPreview);
  const ask = t.mock.fn(async () => false);
  const load = t.mock.fn(() => [{ role: 'assistant', content: 'Bridge reply' }]);
  const state = await scannedViewer(t, {
    scan_sessions: () => inventory(rows, { externalApps: ['t3code', 'magpie'] }),
    load_session_messages: load,
    preview_session_deletion: preview,
  }, ask);
  state.hideAuxiliary = false;
  assert.equal(state.cleanOptions.cockpit, false);
  assert.deepEqual(state.externalSources, [{ id: 't3code', count: 2 }, { id: 'magpie', count: 1 }]);
  for (const id of ['t3code', 'magpie']) {
    state.showSource(id);
    const row = state.filteredSessions[0];
    assert.equal(row.providerId, id);
    assert.equal(state.externalSource, id);
    assert.equal(state.originOptions.some(o => o.value === id), false);
    assert.equal(state.checkedCount, 0);
    state.toggleCheck(JSON.stringify([row.providerId, row.sourcePath]));
    assert.equal(state.deletableRows.length, 0);
    assert.equal(state.canBatchExport, true);
    await state.selectSession(row);
    assert.equal(load.mock.calls.at(-1).arguments[0].providerId, id);
    state.deleteSelectedSession();
    assert.equal(preview.mock.callCount(), 0);
  }
  state.showSource('sessions');
  assert.equal(state.checkedCount, 0);
  state.toggleAllChecked();
  assert.equal(state.checkedCount, 4);
  assert.equal(state.canBatchExport, true);
  state.cleanOptions.cockpit = true;
  await state.batchDelete();
  assert.deepEqual(preview.mock.calls[0].arguments[0].sessions.map(row => row.sessionId), ['shared', 'index']);
  const [[message]] = callArgs(ask);
  assert.match(message, /skipReadOnly/);
  assert.match(message, /confirmT3Indexes/);
  assert.match(message, /cleanup\.cockpit\.confirm/);
});

test('the display option reveals background, index-only and title-only rows together', async t => {
  const magpie = (id, backgroundRequest, indexOnly = false) => ({
    ...session(id), title: 'Example ' + id, providerId: 'magpie', backgroundRequest, indexOnly,
  });
  const title = { ...session('title'), providerId: 't3code', titleOnlyPath: '/demo/annotations/title.pbtxt' };
  const helper = { ...session('helper'), providerId: 't3code', backgroundRequest: true };
  const rows = [
    session('app'), title, helper, magpie('chat', false), magpie('ordinary-index', false, true),
    magpie('probe', true), magpie('probe-index', true, true), magpie('automation', true),
  ];
  const state = await scannedViewer(t, {
    scan_sessions: () => inventory(rows, { externalApps: ['magpie', 't3code'], magpieStoreAvailable: true }),
  });
  assert.equal(state.hideAuxiliary, true);
  assert.equal(state.sessionCount, 2);
  assert.deepEqual(state.externalSources.map(row => row.count), [1, 0]);
  assert.equal(state.originOptions[0].count, 2);
  assert.equal(state.scanStatus.magpieStoreAvailable, true);
  state.showSource('magpie');
  state.searchQuery = 'Exam';
  const visibleTree = state.listTree;
  state.searchQuery = 'Example';
  assert.equal(state.listTree, visibleTree);
  state.toggleAllChecked();
  assert.deepEqual(state.checkedRows.map(row => row.sessionId), ['chat']);
  state.hideAuxiliary = false;
  assert.equal(state.checkedCount, 0);
  assert.equal(state.sessionCount, rows.length);
  assert.deepEqual(state.externalSources.map(row => row.count), [5, 2]);
  assert.equal(state.filteredSessions.length, 5);
  state.toggleAllChecked();
  assert.equal(state.checkedRows.length, 5);
  assert.equal(state.deletableRows.length, 0);
  state.hideAuxiliary = true;
  assert.equal(state.checkedCount, 0);
  state.searchQuery = 'probe-';
  assert.equal(state.filteredSessions.length, 0);
  for (const id of ['probe-index', 'automation']) {
    state.searchQuery = id.toUpperCase();
    assert.deepEqual(state.filteredSessions.map(row => row.sessionId), [id]);
    assert.deepEqual(state.families.map(({ root }) => root.sessionId), [id]);
  }
  state.showSource('t3code');
  state.searchQuery = 'helper';
  assert.deepEqual(state.filteredSessions.map(row => row.sessionId), ['helper']);
  state.searchQuery = 'title';
  assert.deepEqual(state.filteredSessions.map(row => row.sessionId), ['title']);
  state.searchQuery = '';
  assert.equal(state.filteredSessions.length, 0);
  state.hideAuxiliary = false;
  assert.deepEqual(state.filteredSessions.map(row => row.sessionId), ['title', 'helper']);
  await state.selectSession(state.filteredSessions[0]);
  assert.equal(state.messageError, '');
  state.toggleCheck(state.selectedKey);
  assert.equal(state.canBatchExport, false);
  state.toggleAllChecked();
  assert.equal(state.deletableRows.length, 0);
  assert.equal(state.canBatchExport, true);
  state.hideAuxiliary = true;
  assert.equal(state.selectedSession, null);
});

test('only verified empty sessions disappear and only known probes use the probe label', async t => {
  const empty = { ...session('b814f092-142b-44dd-9c42-826799051402'), emptySession: true };
  const unknown = { ...empty, providerId: 'magpie', sourcePath: '/magpie/empty.db' };
  const probe = { ...session('probe'), providerId: 'magpie', emptySession: true, backgroundRequest: true };
  const missingLog = { ...session('missing-log'), providerId: 'magpie' };
  const load = t.mock.fn(() => []);
  const state = await scannedViewer(t, {
    scan_sessions: () => inventory([empty, unknown, probe, missingLog], { externalApps: ['magpie'] }),
    load_session_messages: load,
  });
  assert.equal(load.mock.callCount(), 0);
  assert.equal(state.sessionCount, 1);
  assert.equal(state.externalSources[0].count, 1);
  assert.equal(state.sessionName(empty), 'b814f092-142');
  assert.equal(state.sessionName(unknown), 'b814f092-142');
  assert.equal(state.sessionName(probe), 'sessionViewer.modelProbe');
  await state.selectSession(state.filteredSessions[0]);
  assert.deepEqual(state.filteredSessions.map(row => row.sessionId), ['missing-log']);
  state.searchQuery = 'b814f092';
  assert.equal(state.filteredSessions.length, 0);
  state.searchQuery = empty.sessionId.toUpperCase();
  assert.deepEqual(state.filteredSessions.map(row => row.providerId), ['antigravity', 'magpie']);
  state.searchQuery = '';
  state.hideAuxiliary = false;
  assert.equal(state.sessionCount, 4);
  assert.equal(state.externalSources[0].count, 3);
});

test('the previous display choice survives the filter change and never changes cleanup settings', async t => {
  const save = t.mock.fn();
  const state = await scannedViewer(t, {
    scan_sessions: () => inventory([{ ...session('idx'), indexOnly: true }]),
  }, undefined, { getItem: key => key === 'anti-power-hide-index-only' ? 'false' : null, setItem: save });
  assert.equal(state.filteredSessions.length, 1);
  assert.equal(state.activeOptionCount, 0);
  state.hideAuxiliary = true;
  await settled();
  assert.equal(state.filteredSessions.length, 0);
  assert.deepEqual(callArgs(save), [['anti-power-hide-index-only', 'true']]);
});

test('mixed selection exports full copies and deletes only writable rows after confirmation', async t => {
  const bridge = (providerId, indexOnly) => ({
    ...session(providerId + (indexOnly ? '-index' : '-full')), providerId, indexOnly,
  });
  const full = [session('app'), bridge('t3code', false), bridge('magpie', false)];
  const indexes = [bridge('t3code', true), bridge('magpie', true)];
  const titleOnly = { ...session('title-only'), providerId: 't3code', titleOnlyPath: '/demo/annotations/title.pbtxt' };
  const rows = [...full, ...indexes, titleOnly];
  const md = t.mock.fn(() => '/exports/example.md');
  const zip = t.mock.fn(() => '/exports/example.zip');
  const preview = t.mock.fn(emptyPreview);
  const remove = t.mock.fn(() => ({ ...noPendingCleanup, errors: [null, null], orphanIndexesDeleted: 0 }));
  const ask = t.mock.fn(async () => true);
  const state = await scannedViewer(t, {
    scan_sessions: () => inventory(rows, { externalApps: ['t3code', 'magpie'] }),
    load_session_messages: ({ providerId }) => [{ role: 'user', content: providerId, ts: null }],
    export_session_markdown: md, export_session_archive: zip,
    preview_session_deletion: preview, delete_sessions: remove,
  }, ask);
  state.hideAuxiliary = false;
  state.toggleAllChecked();
  await state.batchExport('md');
  assert.deepEqual(callArgs(md).map(([arg]) => arg.title), full.map(row => row.sessionId));
  await state.batchExport('zip');
  assert.deepEqual(callArgs(zip).map(([arg]) => arg.sourcePath), full.map(row => row.sourcePath));
  assert.deepEqual(state.batchResult.issues.map(issue => issue.sourcePath), [...indexes.map(row => row.sourcePath), titleOnly.titleOnlyPath]);
  await state.batchDelete();
  assert.match(callArgs(ask)[0][0], /skipReadOnly/);
  for (const command of [preview, remove]) {
    assert.deepEqual(callArgs(command)[0][0].sessions.map(row => row.sessionId), ['app', 't3code-index']);
  }
  assert.equal(state.deleteResult.deleted, 2);
});

test('refresh discovers installed apps before their first session and keeps an empty source open', async t => {
  const scan = t.mock.fn(() => inventory([], { externalApps: ['magpie'] }));
  scan.mock.mockImplementationOnce(() => inventory());
  const state = await scannedViewer(t, { scan_sessions: scan });
  assert.deepEqual(state.externalSources, []);
  await state.refreshSessions();
  assert.deepEqual(state.externalSources, [{ id: 'magpie', count: 0 }]);
  assert.equal(state.scanStatus.magpieStoreAvailable, false);
  state.showSource('magpie');
  await state.refreshSessions();
  assert.equal(state.externalSource, 'magpie');
});

test('a sidebar choice supersedes a pending deep link and clears its search', async t => {
  const result = inventory([session('app'), { ...session('other'), providerId: 't3code' }], {
    externalApps: ['t3code'],
  });
  const next = Promise.withResolvers();
  const scan = t.mock.fn(() => next.promise);
  scan.mock.mockImplementationOnce(() => result);
  const state = await scannedViewer(t, { scan_sessions: scan, load_session_messages: () => [] });
  state.searchQuery = 'app';
  state.openSession(target('app'));
  state.showSource('t3code');
  next.resolve(result);
  await settled();
  assert.equal(state.searchQuery, '');
  assert.equal(state.selectedSession, null);
  assert.deepEqual(state.filteredSessions.map(row => row.sessionId), ['other']);
});

test('refresh clears a missing bridge filter and updates the pending Cockpit notice', async t => {
  const scan = t.mock.fn(() => inventory());
  scan.mock.mockImplementationOnce(() => inventory([{ ...session('demo'), providerId: 'magpie' }], {
    externalApps: ['magpie'], magpieStoreAvailable: true, cockpitCleanupPending: true,
  }));
  const state = await scannedViewer(t, { scan_sessions: scan });
  assert.equal(state.scanStatus.cockpitCleanupPending, true);
  state.showSource('magpie');
  await state.refreshSessions();
  assert.equal(state.filterOrigin, '');
  assert.equal(state.scanStatus.cockpitCleanupPending, false);
  assert.deepEqual(state.externalSources, []);
  assert.equal(state.scanStatus.magpieStoreAvailable, false);
});
