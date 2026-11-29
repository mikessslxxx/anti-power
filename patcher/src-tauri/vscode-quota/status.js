((context, status, server, vscode, chatApi) => {
  const item = status.item;
  const locale = vscode.env.language;
  const zh = /^zh(?:-|$)/i.test(locale);
  const percent = new Intl.NumberFormat(locale, { style: 'percent', maximumFractionDigits: 1 });
  const number = new Intl.NumberFormat(locale, { maximumFractionDigits: 1 });
  const date = new Intl.DateTimeFormat(locale, { dateStyle: 'medium', timeStyle: 'short' });
  let pending = false;
  let disposed = false;
  let suffix = '';
  let baseTooltip = item.tooltip;
  let quotaTooltip;
  let quotas = [];
  let sessionMetrics = null;
  let routeId = '';
  let routeView;
  const watchedViews = new WeakSet();
  let sessionRevision;
  let refreshTimer;
  let sessionRequest;
  let lastSessionRequestAt = 0;

  function quotaRows(quota) {
    const now = Date.now();
    const groups = quota.groups?.length ? quota.groups : [{ buckets: quota.buckets }];
    return groups.flatMap(group => (group.buckets ?? []).flatMap(bucket => {
      const reset = Date.parse(bucket.resetTime);
      const value = bucket.remainingFraction;
      let remaining;
      if (bucket.disabled === true || (value == null && reset > now)) remaining = 0;
      else if (value != null && Number.isFinite(Number(value))) remaining = Math.max(0, Math.min(1, Number(value)));
      else return [];

      const poolHint = [group.displayName, bucket.bucketId, bucket.displayName].join(' ');
      let pool = group.displayName || '';
      if (/\bcarbon\b/i.test(poolHint)) pool = 'Gemini 4 Carbon';
      else if (/\bargon\b/i.test(poolHint)) pool = 'Gemini 4 Argon';
      else if (/\b(?:3p|claude|anthropic|gpt|openai|sonnet|opus|haiku)\b|third[-_\s]?party/i.test(poolHint)) pool = 'Claude & GPT';
      else if (/gemini/i.test(poolHint)) pool = 'Gemini';

      const windowHint = [bucket.window, bucket.bucketId, bucket.displayName].join(' ');
      let window = bucket.displayName || (zh ? '额度' : 'quota');
      if (/(?:^|[-_\s])5h(?:$|[-_\s])|five[-_\s]?hour/i.test(windowHint)) window = zh ? '5 小时' : '5h';
      else if (/week|(?:^|[-_\s])7d(?:$|[-_\s])/i.test(windowHint)) window = zh ? '周限' : 'weekly';

      const label = [pool, window].filter(Boolean).join(' ');
      const detail = zh ? `${label} · 剩余 ${percent.format(remaining)}` : `${label} · ${percent.format(remaining)} left`;
      const resetDetail = reset > now
        ? zh ? `${date.format(reset)} 重置` : `Resets ${date.format(reset)}`
        : zh ? '重置时间未知' : 'Reset time unknown';
      return [{ remaining, detail, resetDetail }];
    }));
  }

  function latestSessionMetrics(trajectory) {
    const steps = trajectory?.steps ?? [];
    const index = steps.findLastIndex(step => step.type === 'CORTEX_STEP_TYPE_PLANNER_RESPONSE' &&
      step.status === 'CORTEX_STEP_STATUS_DONE' && step.metadata?.modelUsage);
    if (index < 0) return null;
    const metadata = steps[index].metadata;
    const stepIndex = Number(metadata.sourceTrajectoryStepInfo?.stepIndex ?? index);
    const call = (metadata.generatorMetadata?.find(entry => entry.chatModel) ??
      trajectory.generatorMetadata?.findLast(entry => entry.stepIndices?.some(i => Number(i) === stepIndex)))?.chatModel;
    const firstToken = String(call?.timeToFirstToken ?? '').match(/^(\d+(?:\.\d+)?)s$/);
    const ttft = firstToken ? Number(firstToken[1]) : null;
    const duration = (Date.parse(metadata.finishedGeneratingAt ?? metadata.completedAt) - Date.parse(metadata.createdAt)) / 1000;
    const { inputTokens, cacheReadTokens, outputTokens } = metadata.modelUsage;
    const output = Number(outputTokens);
    const speed = outputTokens != null && Number.isSafeInteger(output) && output >= 0 &&
      duration >= 0.5 && (ttft == null || ttft <= duration + 0.01) ? output / duration : null;
    const window = call?.chatStartMetadata?.contextWindowMetadata;
    const used = Number(inputTokens ?? 0) + Number(cacheReadTokens ?? 0) + (output || 0);
    const max = Number(window?.maxContextTokens);
    const hasContext = Number.isSafeInteger(used) && used > 0 && Number.isSafeInteger(max) && max > 0;
    if (speed == null && ttft == null && !hasContext) return null;
    return { speed, ttft, context: hasContext ? { used, max } : null };
  }

  function render() {
    const text = item.text;
    const base = suffix && text.endsWith(suffix) ? text.slice(0, -suffix.length) : text;
    const lowest = quotas.reduce((min, row) => !min || row.remaining < min.remaining ? row : min, null);
    const { speed, ttft, context: ctx } = sessionMetrics ?? {};
    const summary = [];
    const details = [];
    if (speed != null) {
      const value = `${number.format(speed)} t/s`;
      summary.push(value);
      details.push(zh ? `输出速度 ${value}` : `Output speed ${value}`);
    }
    if (ttft != null) {
      const value = `${number.format(ttft)}s`;
      summary.push(zh ? `首字 ${value}` : `TTFT ${value}`);
      details.push(zh ? `首字延迟 ${value}` : `Time to first token ${value}`);
    }
    if (ctx) {
      const value = percent.format(ctx.used / ctx.max);
      const tokens = `${number.format(ctx.used)} / ${number.format(ctx.max)}`;
      summary.push(zh ? `上下文 ${value}` : `Ctx ${value}`);
      details.push(zh ? `上下文 ${tokens} (${value})` : `Context ${tokens} tokens (${value})`);
    }
    const textSummary = summary.length ? summary.join(' · ') : lowest?.detail;
    suffix = textSummary ? ` · ${textSummary}` : '';
    if (text !== base + suffix) item.text = base + suffix;

    if (item.tooltip !== quotaTooltip) baseTooltip = item.tooltip;
    if (!quotas.length && !details.length) {
      if (item.tooltip === quotaTooltip) item.tooltip = baseTooltip;
      quotaTooltip = undefined;
      return;
    }
    const tooltip = new vscode.MarkdownString();
    if (baseTooltip) tooltip.appendText(baseTooltip).appendMarkdown('\n\n');
    if (details.length) {
      tooltip.appendText(zh ? '当前会话 · 最近一次调用' : 'Current chat · Latest call').appendMarkdown('\n\n');
      tooltip.appendText(details.join(' · ')).appendMarkdown('\n\n');
    }
    for (const row of quotas) {
      tooltip.appendText(`${row.detail} · ${row.resetDetail}`).appendMarkdown('\n\n');
    }
    if (item.tooltip !== quotaTooltip || tooltip.value !== quotaTooltip?.value) {
      quotaTooltip = tooltip;
      item.tooltip = quotaTooltip;
    }
  }

  async function callHub(serverUrl, method, body, signal = AbortSignal.timeout(5000)) {
    const url = new URL(serverUrl);
    if (url.protocol !== 'http:' || url.hostname !== '127.0.0.1' || !url.port) throw new Error('Local hub unavailable');
    const response = await fetch(`${url.origin}/exa.language_server_pb.LanguageServerService/${method}`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', 'x-codeium-csrf-token': server.csrfToken },
      body: JSON.stringify(body),
      redirect: 'error',
      signal,
    });
    if (!response.ok) throw new Error('Hub request failed');
    const result = await response.json();
    return result.response ?? result;
  }

  function queueSessionRefresh(immediate = false) {
    if (disposed || !routeId || !status.authStatus?.signedIn || refreshTimer) return;
    const delay = immediate ? 0 : Math.max(600, 4000 - (Date.now() - lastSessionRequestAt));
    refreshTimer = setTimeout(() => {
      refreshTimer = undefined;
      if (sessionRequest) queueSessionRefresh();
      else void refreshSession();
    }, delay);
    refreshTimer.unref();
  }

  async function refreshSession() {
    const id = routeId;
    const auth = status.authStatus;
    if (!id || !auth?.signedIn || disposed) return;
    const request = new AbortController();
    sessionRequest = request;
    lastSessionRequestAt = Date.now();
    try {
      const serverUrl = server.getServerUrl();
      const result = await callHub(serverUrl, 'GetCascadeTrajectory', { cascadeId: id, disableRehydration: true },
        AbortSignal.any([request.signal, AbortSignal.timeout(5000)]));
      if (request.signal.aborted || status.authStatus !== auth || server.getServerUrl() !== serverUrl) return;
      sessionMetrics = latestSessionMetrics(result.trajectory);
      render();
    } catch {
      if (!request.signal.aborted) {
        sessionMetrics = null;
        render();
      }
    } finally {
      if (sessionRequest === request) sessionRequest = undefined;
    }
  }

  function clearSessionMetrics() {
    clearTimeout(refreshTimer);
    refreshTimer = undefined;
    sessionRequest?.abort();
    sessionRequest = undefined;
    sessionMetrics = null;
    sessionRevision = undefined;
    lastSessionRequestAt = 0;
  }

  const onRouteChange = chatApi.handleDidChangeUrl;
  chatApi.handleDidChangeUrl = function (view, event) {
    if (view.type === 'main' && typeof event.path === 'string') {
      if (!watchedViews.has(view)) {
        watchedViews.add(view);
        view.subscriptions.push({ dispose() {
          if (routeView !== view || disposed) return;
          routeView = undefined;
          routeId = '';
          clearSessionMetrics();
          render();
        } });
      }
      const id = event.path.match(/^\/c\/([a-f\d]{8}(?:-[a-f\d]{4}){3}-[a-f\d]{12})$/i)?.[1] ?? '';
      if (id !== routeId || view !== routeView) {
        clearSessionMetrics();
        routeId = id;
        routeView = view;
        render();
        queueSessionRefresh(true);
      }
    }
    return onRouteChange.call(this, view, event);
  };

  const onConversationsChange = chatApi.updateAgentStatusContext;
  chatApi.updateAgentStatusContext = function (event) {
    const result = onConversationsChange.call(this, event);
    const active = routeId && event.conversations?.find(row =>
      (row.cascadeId ?? row.conversationId ?? row.id ?? row.summary?.cascadeId) === routeId)?.summary;
    if (active) {
      const modified = active.lastModifiedTime;
      const revision = [modified?.seconds ?? modified, modified?.nanos, active.stepCount, active.notFullyIdle].join(':');
      if (revision !== sessionRevision) {
        sessionRevision = revision;
        queueSessionRefresh();
      }
    }
    return result;
  };

  async function refreshQuota() {
    if (disposed || pending) return;
    const auth = status.authStatus;
    if (!auth?.signedIn) {
      return;
    }
    pending = true;
    try {
      const serverUrl = server.getServerUrl();
      const result = await callHub(serverUrl, 'RetrieveUserQuotaSummary', {});
      if (disposed) return;
      if (status.authStatus !== auth || server.getServerUrl() !== serverUrl) return;
      quotas = quotaRows(result);
      render();
    } catch {
      if (!disposed && status.authStatus === auth && quotas.length) {
        quotas = [];
        render();
      }
    } finally {
      pending = false;
      if (status.authStatus !== auth) void refreshQuota();
    }
  }

  const onAuthChange = status.onDidChangeAuthStatus;
  status.onDidChangeAuthStatus = async function (...args) {
    await onAuthChange.apply(this, args);
    clearSessionMetrics();
    quotas = [];
    render();
    queueSessionRefresh(true);
    void refreshQuota();
  };
  const timer = setInterval(refreshQuota, 30_000);
  timer.unref();
  context.subscriptions.push({ dispose() {
    disposed = true;
    clearInterval(timer);
    clearSessionMetrics();
  } });
  void refreshQuota();
})(a, p, u, l, $a);
