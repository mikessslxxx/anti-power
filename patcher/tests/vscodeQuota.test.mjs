import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { test } from 'node:test';
import { runInNewContext } from 'node:vm';
const assets = new URL('../src-tauri/vscode-quota/', import.meta.url);

const source = await readFile(new URL('./status.js', assets), 'utf8');
const quota = { buckets: [{ remainingFraction: 0.5, displayName: '5h' }] };
const tick = () => new Promise(resolve => setImmediate(resolve));

function activate({ rejectRegistration = false, readOnlyCallback = false, host } = {}) {
  const context = host?.context ?? { subscriptions: rejectRegistration ? Object.freeze([]) : [] };
  const baseTooltip = host?.baseTooltip ?? { value: '**Original markdown**' };
  const item = host?.item ?? { text: 'Antigravity', tooltip: baseTooltip };
  const authChange = host?.authChange ?? async function (authStatus) {
    this.authStatus = authStatus;
    if (authStatus.fail) throw Error('auth update failed');
    return 'auth';
  };
  const status = host?.status ?? { item, authStatus: { signedIn: true }, onDidChangeAuthStatus: authChange };
  const routeChange = host?.routeChange ?? (() => 'route');
  const conversationsChange = host?.conversationsChange ?? (() => 'conversations');
  const chat = host?.chat ?? { handleDidChangeUrl: routeChange, updateAgentStatusContext: conversationsChange };
  if (readOnlyCallback) Object.defineProperty(chat, 'updateAgentStatusContext', { writable: false });
  const timeouts = new Map();
  const intervals = new Map();
  function schedule(timers, fn) {
    const timer = { unref() {} };
    timers.set(timer, fn);
    return timer;
  }
  const requests = [];
  let activationError;
  runInNewContext(`try {\n${source}\n} catch (error) { recordError(error); }`, {
    recordError: error => { activationError = error; },
    a: context,
    p: status,
    u: { getServerUrl: () => 'http://127.0.0.1:12345', csrfToken: 'synthetic' },
    l: { env: { language: 'en-US' }, MarkdownString: class {
      value = '';
      appendText(text) { assert.equal(typeof text, 'string'); return this.appendMarkdown(text); }
      appendMarkdown(text) { this.value += text; return this; }
    } },
    $a: chat,
    URL, AbortController, AbortSignal,
    setTimeout: fn => schedule(timeouts, fn),
    clearTimeout: timer => timeouts.delete(timer),
    setInterval: fn => schedule(intervals, fn),
    clearInterval: timer => intervals.delete(timer),
    fetch: (url, { signal }) => new Promise(resolve => requests.push({
      method: url.split('/').at(-1), signal, resolve: result => resolve({ ok: true, json: async () => result }),
    })),
  });
  if (!rejectRegistration && !readOnlyCallback && activationError) throw activationError;
  return { context, status, chat, item, baseTooltip, timeouts, intervals, requests, authChange, routeChange, conversationsChange, activationError };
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
  const { context, status, chat, item, timeouts, intervals, requests, authChange, routeChange, conversationsChange } = activate();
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
  assert.equal(chat.handleDidChangeUrl, routeChange);
  assert.equal(chat.updateAgentStatusContext, conversationsChange);
  assert.equal(status.onDidChangeAuthStatus, authChange);
  requests[0].resolve(quota);
  requests[1].resolve({});
  await tick();
  assert.equal(item.text, 'Antigravity');
});

test('failed activation releases the interval and restores all callbacks', () => {
  const { status, chat, timeouts, intervals, requests, authChange, routeChange, conversationsChange, activationError } =
    activate({ rejectRegistration: true });
  assert.equal(activationError?.name, 'TypeError');
  assert.equal(timeouts.size + intervals.size + requests.length, 0);
  assert.equal(chat.handleDidChangeUrl, routeChange);
  assert.equal(chat.updateAgentStatusContext, conversationsChange);
  assert.equal(status.onDidChangeAuthStatus, authChange);
});

test('a read-only host callback rolls back the other callback changes', () => {
  const { status, chat, intervals, requests, authChange, routeChange, conversationsChange, activationError } =
    activate({ readOnlyCallback: true });
  assert.match(activationError?.message, /Could not register quota callbacks/);
  assert.equal(intervals.size + requests.length, 0);
  assert.equal(chat.handleDidChangeUrl, routeChange);
  assert.equal(chat.updateAgentStatusContext, conversationsChange);
  assert.equal(status.onDidChangeAuthStatus, authChange);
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
  let routeCalls = 0;
  let conversationCalls = 0;
  let authCalls = 0;
  const baseTooltip = { value: '**Original markdown**' };
  const item = { text: 'Antigravity', tooltip: baseTooltip };
  const routeChange = () => (++routeCalls, 'route');
  const conversationsChange = () => (++conversationCalls, 'conversations');
  const authChange = async function (authStatus) { authCalls++; this.authStatus = authStatus; return 'auth'; };
  const host = {
    context: { subscriptions: [] },
    baseTooltip,
    item,
    routeChange,
    conversationsChange,
    authChange,
    status: { item, authStatus: { signedIn: true }, onDidChangeAuthStatus: authChange },
    chat: { handleDidChangeUrl: routeChange, updateAgentStatusContext: conversationsChange },
  };
  const first = activate({ host });
  first.requests[0].resolve(quota);
  await tick();
  assert.match(item.text, /50% left/);
  first.context.subscriptions.pop().dispose();
  assert.equal(item.text, 'Antigravity');
  assert.equal(item.tooltip, baseTooltip);
  assert.equal(host.chat.handleDidChangeUrl, routeChange);
  assert.equal(host.chat.updateAgentStatusContext, conversationsChange);
  assert.equal(host.status.onDidChangeAuthStatus, authChange);

  const second = activate({ host });
  assert.equal(second.intervals.size, 1);
  assert.equal(second.requests.length, 1);
  second.requests[0].resolve(quota);
  await tick();
  assert.match(item.text, /50% left/);
  const view = { type: 'main', subscriptions: [] };
  host.chat.handleDidChangeUrl(view, { path: '/c/10000000-0000-4000-8000-000000000001' });
  host.chat.updateAgentStatusContext({ conversations: [] });
  await host.status.onDidChangeAuthStatus({ signedIn: true });
  assert.deepEqual([routeCalls, conversationCalls, authCalls], [1, 1, 1]);
  assert.equal(view.subscriptions.length, 1);
  assert.equal(first.timeouts.size + first.intervals.size, 0);
  second.context.subscriptions.pop().dispose();
  assert.equal(second.timeouts.size + second.intervals.size, 0);
  assert.equal(view.subscriptions.length, 0);
  assert.equal(item.text, 'Antigravity');
  assert.equal(item.tooltip, baseTooltip);
  assert.equal(host.chat.handleDidChangeUrl, routeChange);
  assert.equal(host.chat.updateAgentStatusContext, conversationsChange);
  assert.equal(host.status.onDidChangeAuthStatus, authChange);
});
