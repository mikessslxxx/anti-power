import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { mock, test } from 'node:test';
import { runInNewContext } from 'node:vm';
const assets = new URL('../src-tauri/vscode-quota/', import.meta.url);

const source = await readFile(new URL('./status.js', assets), 'utf8');
const quota = { buckets: [{ remainingFraction: 0.5, displayName: '5h' }] };
const tick = () => new Promise(resolve => setImmediate(resolve));

function createHost() {
  const context = { subscriptions: [] };
  const baseTooltip = { value: '**Original markdown**' };
  const item = { text: 'Antigravity', tooltip: baseTooltip };
  const authChange = mock.fn(async function (authStatus) {
    this.authStatus = authStatus;
    if (authStatus.fail) throw Error('auth update failed');
    return 'auth';
  });
  const status = { item, authStatus: { signedIn: true }, onDidChangeAuthStatus: authChange };
  const routeChange = mock.fn(() => 'route');
  const conversationsChange = mock.fn(() => 'conversations');
  const chat = { handleDidChangeUrl: routeChange, updateAgentStatusContext: conversationsChange };
  return { context, status, chat, item, baseTooltip, routeChange, conversationsChange, authChange };
}

function assertCallbacksRestored(host) {
  assert.equal(host.chat.handleDidChangeUrl, host.routeChange);
  assert.equal(host.chat.updateAgentStatusContext, host.conversationsChange);
  assert.equal(host.status.onDidChangeAuthStatus, host.authChange);
}

function activate(host = createHost(), expectedError) {
  const timeouts = new Map();
  const intervals = new Map();
  function schedule(timers, fn) {
    const timer = { unref() {} };
    timers.set(timer, fn);
    return timer;
  }
  const requests = [];
  const run = () => runInNewContext(source + '(context, status, server, vscode, chat)', {
    context: host.context,
    status: host.status,
    server: { getServerUrl: () => 'http://127.0.0.1:12345', csrfToken: 'synthetic' },
    vscode: { env: { language: 'en-US' }, MarkdownString: class {
      value = '';
      appendText(text) { assert.equal(typeof text, 'string'); return this.appendMarkdown(text); }
      appendMarkdown(text) { this.value += text; return this; }
    } },
    chat: host.chat,
    URL, AbortController, AbortSignal,
    setTimeout: fn => schedule(timeouts, fn),
    clearTimeout: timer => timeouts.delete(timer),
    setInterval: fn => schedule(intervals, fn),
    clearInterval: timer => intervals.delete(timer),
    fetch: (url, { signal }) => new Promise(resolve => requests.push({
      method: url.split('/').at(-1), signal, resolve: result => resolve({ ok: true, json: async () => result }),
    })),
  });
  if (expectedError) assert.throws(run, expectedError);
  else run();
  return { ...host, timeouts, intervals, requests };
}

test('auth change cancels the old quota request and ignores its late response', async () => {
  const { context, status, item, baseTooltip, requests } = activate();
  const old = requests[0];
  assert.equal(await status.onDidChangeAuthStatus({ signedIn: true }), 'auth');
  assert.equal(old.signal.aborted, true);
  assert.equal(requests.length, 2);
  requests[1].resolve(quota);
  await tick();
  assert.match(item.text, /50% left/);
  assert.match(item.tooltip.value, /^\*\*Original markdown\*\*/);
  old.resolve({ buckets: [{ remainingFraction: 0, displayName: '5h' }] });
  await tick();
  assert.match(item.text, /50% left/);
  context.subscriptions[0].dispose();
  assert.equal(item.text, 'Antigravity');
  assert.equal(item.tooltip, baseTooltip);
});

test('disposal aborts quota and session requests, clears timers and unhooks callbacks', async () => {
  const host = activate();
  const { context, chat, item, timeouts, intervals, requests } = host;
  const view = { type: 'main', subscriptions: [] };
  assert.equal(chat.handleDidChangeUrl(view, { path: '/c/10000000-0000-4000-8000-000000000001' }), 'route');
  const [[timer, refresh]] = timeouts;
  timeouts.delete(timer);
  refresh();
  assert.deepEqual(requests.map(request => request.method), ['RetrieveUserQuotaSummary', 'GetCascadeTrajectory']);
  assert.equal(chat.updateAgentStatusContext({ conversations: [{
    cascadeId: '10000000-0000-4000-8000-000000000001', summary: { stepCount: 1 },
  }] }), 'conversations');
  assert.equal(timeouts.size, 1);
  context.subscriptions[0].dispose();
  assert.equal(timeouts.size + intervals.size, 0);
  assert.equal(view.subscriptions.length, 0);
  assert.ok(requests.every(request => request.signal.aborted));
  assertCallbacksRestored(host);
  requests[0].resolve(quota);
  requests[1].resolve({});
  await tick();
  assert.equal(item.text, 'Antigravity');
});

test('failed activation releases timers and restores all callbacks', () => {
  for (const [failRegistration, error] of [
    [host => Object.freeze(host.context.subscriptions), { name: 'TypeError' }],
    [host => Object.defineProperty(host.chat, 'updateAgentStatusContext', { writable: false }),
      /Could not register quota callbacks/],
  ]) {
    const host = createHost();
    failRegistration(host);
    const { timeouts, intervals, requests } = activate(host, error);
    assert.equal(timeouts.size + intervals.size + requests.length, 0);
    assertCallbacksRestored(host);
  }
});

test('changing chats detaches the old view and disposing the active view clears its refresh', () => {
  const { context, chat, timeouts } = activate();
  const oldView = { type: 'main', subscriptions: [] };
  const view = { type: 'main', subscriptions: [] };
  const event = { path: '/c/10000000-0000-4000-8000-000000000001' };
  chat.handleDidChangeUrl(oldView, event);
  const old = oldView.subscriptions[0];
  chat.handleDidChangeUrl(view, event);
  assert.equal(oldView.subscriptions.length, 0);
  assert.equal(view.subscriptions.length, 1);
  old.dispose();
  assert.equal(timeouts.size, 1);
  view.subscriptions[0].dispose();
  assert.equal(timeouts.size, 0);
  context.subscriptions[0].dispose();
});

test('a rejected auth callback still clears quota from the previous account', async () => {
  const { context, status, item, baseTooltip, requests } = activate();
  requests[0].resolve(quota);
  await tick();
  assert.match(item.text, /50% left/);
  await assert.rejects(status.onDidChangeAuthStatus({ signedIn: false, fail: true }), /auth update failed/);
  assert.equal(item.text, 'Antigravity');
  assert.equal(item.tooltip, baseTooltip);
  assert.equal(requests.length, 1);
  context.subscriptions[0].dispose();
});

test('route exit still detaches the view when render throws', () => {
  const { context, chat, item, timeouts } = activate();
  const view = { type: 'main', subscriptions: [] };
  chat.handleDidChangeUrl(view, { path: '/c/10000000-0000-4000-8000-000000000001' });
  assert.equal(view.subscriptions.length, 1);
  assert.equal(timeouts.size, 1);
  const subscription = view.subscriptions[0];
  let text = item.text;
  let failRender = true;
  Object.defineProperty(item, 'text', {
    configurable: true,
    get() { if (failRender) throw Error('render failed'); return text; },
    set(value) { text = value; },
  });
  chat.handleDidChangeUrl(view, { path: '/' });
  assert.equal(view.subscriptions.length, 0);
  assert.equal(timeouts.size, 0);
  failRender = false;
  subscription.dispose();
  chat.handleDidChangeUrl(view, { path: '/c/10000000-0000-4000-8000-000000000001' });
  assert.equal(view.subscriptions.length, 1);
  assert.equal(timeouts.size, 1);
  context.subscriptions[0].dispose();
});

test('re-activation after disposal hooks callbacks cleanly without double-wrapping', async () => {
  const host = createHost();
  const { item, baseTooltip } = host;
  const first = activate(host);
  first.requests[0].resolve(quota);
  await tick();
  assert.match(item.text, /50% left/);
  first.context.subscriptions.pop().dispose();
  assert.equal(item.text, 'Antigravity');
  assert.equal(item.tooltip, baseTooltip);
  assertCallbacksRestored(host);

  const second = activate(host);
  assert.equal(second.intervals.size, 1);
  assert.equal(second.requests.length, 1);
  second.requests[0].resolve(quota);
  await tick();
  assert.match(item.text, /50% left/);
  const view = { type: 'main', subscriptions: [] };
  host.chat.handleDidChangeUrl(view, { path: '/c/10000000-0000-4000-8000-000000000001' });
  host.chat.updateAgentStatusContext({ conversations: [] });
  await host.status.onDidChangeAuthStatus({ signedIn: true });
  for (const callback of [host.routeChange, host.conversationsChange, host.authChange]) {
    assert.equal(callback.mock.callCount(), 1);
  }
  assert.equal(view.subscriptions.length, 1);
  assert.equal(first.timeouts.size + first.intervals.size, 0);
  second.context.subscriptions.pop().dispose();
  assert.equal(second.timeouts.size + second.intervals.size, 0);
  assert.equal(view.subscriptions.length, 0);
  assert.equal(item.text, 'Antigravity');
  assert.equal(item.tooltip, baseTooltip);
  assertCallbacksRestored(host);
});
