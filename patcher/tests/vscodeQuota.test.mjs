import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { test } from 'node:test';
import { runInNewContext } from 'node:vm';
const assets = new URL('../src-tauri/vscode-quota/', import.meta.url);

const source = await readFile(new URL('./status.js', assets), 'utf8');
const quota = { buckets: [{ remainingFraction: 0.5, displayName: '5h' }] };
const tick = () => new Promise(resolve => setImmediate(resolve));

function activate() {
  const context = { subscriptions: [] };
  const baseTooltip = { value: '**Original markdown**' };
  const item = { text: 'Antigravity', tooltip: baseTooltip };
  const authChange = async function (authStatus) { this.authStatus = authStatus; return 'auth'; };
  const status = { item, authStatus: { signedIn: true }, onDidChangeAuthStatus: authChange };
  const routeChange = () => 'route';
  const conversationsChange = () => 'conversations';
  const chat = { handleDidChangeUrl: routeChange, updateAgentStatusContext: conversationsChange };
  const timeouts = new Map();
  const intervals = new Map();
  function schedule(timers, fn) {
    const timer = { unref() {} };
    timers.set(timer, fn);
    return timer;
  }
  const requests = [];
  runInNewContext(source, {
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
  return { context, status, chat, item, baseTooltip, timeouts, intervals, requests, authChange, routeChange, conversationsChange };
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
  assert.ok(requests.every(request => request.signal.aborted));
  assert.equal(chat.handleDidChangeUrl, routeChange);
  assert.equal(chat.updateAgentStatusContext, conversationsChange);
  assert.equal(status.onDidChangeAuthStatus, authChange);
  requests[0].resolve(quota);
  requests[1].resolve({});
  await tick();
  assert.equal(item.text, 'Antigravity');
});
