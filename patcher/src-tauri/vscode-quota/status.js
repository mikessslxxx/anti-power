((context, status, server, vscode, chatApi) => {
  const item = status.item;
  const locale = vscode.env.language;
  const zh = /^zh(?:-|$)/i.test(locale);
  const percent = new Intl.NumberFormat(locale, { style: 'percent', maximumFractionDigits: 1 });
  const number = new Intl.NumberFormat(locale, { maximumFractionDigits: 1 });
  const date = new Intl.DateTimeFormat(locale, { dateStyle: 'medium', timeStyle: 'short' });
  let quotaRequest;
  let disposed = false;
  let suffix = '';
  let baseTooltip = item.tooltip;
  let quotaTooltip;
  let quotas = [];
  let sessionMetrics = null;
  let routeId = '';
  let routeView;
  let routeSubscription;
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

  function lastResponse(steps, offset) {
    const index = steps.findLastIndex(step => step.type === 'CORTEX_STEP_TYPE_PLANNER_RESPONSE' &&
      step.status === 'CORTEX_STEP_STATUS_DONE' && step.metadata?.modelUsage);
    if (index < 0) return null;
    const metadata = steps[index].metadata;
    return { metadata, stepIndex: Number(metadata.sourceTrajectoryStepInfo?.stepIndex ?? offset + index) };
  }

  async function latestSessionMetrics(read) {
    const { trajectory, numTotalSteps, numTotalGeneratorMetadata } =
      await read('GetCascadeTrajectory', { disableRehydration: true });
    if (!trajectory) return null;

    const { steps = [], generatorMetadata = [] } = trajectory;
    let latest = lastResponse(steps, 0);
    let stepOffset = steps.length;
    while (stepOffset < numTotalSteps) {
      const { steps: page = [] } = await read('GetCascadeTrajectorySteps', { stepOffset });
      // The Hub can repeat the last step of the previous page
      const start = Number(page[0]?.metadata?.sourceTrajectoryStepInfo?.stepIndex ?? stepOffset);
      if (start + page.length <= stepOffset) return null;
      latest = lastResponse(page, start) ?? latest;
      stepOffset = start + page.length;
    }
    if (!latest) return null;

    const { metadata, stepIndex } = latest;
    const findCall = entries => entries.findLast(entry => entry.stepIndices?.some(i => Number(i) === stepIndex))?.chatModel;
    let call = metadata.generatorMetadata?.find(entry => entry.chatModel)?.chatModel ?? findCall(generatorMetadata);
    let generatorMetadataOffset = generatorMetadata.length;
    while (!call && generatorMetadataOffset < numTotalGeneratorMetadata) {
      const { generatorMetadata: page } = await read('GetCascadeTrajectoryGeneratorMetadata', { generatorMetadataOffset });
      if (!page?.length) break;
      call = findCall(page);
      generatorMetadataOffset += page.length;
    }
    return callMetrics(metadata, call);
  }

  function callMetrics(metadata, call) {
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
    if (typeof baseTooltip === 'string') tooltip.appendText(baseTooltip).appendMarkdown('\n\n');
    else if (typeof baseTooltip?.value === 'string') tooltip.appendMarkdown(baseTooltip.value + '\n\n');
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

  async function callHub(serverUrl, method, body, request) {
    const url = new URL(serverUrl);
    if (url.protocol !== 'http:' || url.hostname !== '127.0.0.1' || !url.port) throw new Error('Local hub unavailable');
    const response = await fetch(`${url.origin}/exa.language_server_pb.LanguageServerService/${method}`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', 'x-codeium-csrf-token': server.csrfToken },
      body: JSON.stringify(body),
      redirect: 'error',
      signal: AbortSignal.any([request.signal, AbortSignal.timeout(5000)]),
    });
    if (!response.ok) {
      await response.body?.cancel();
      throw new Error('Hub request failed');
    }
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
      const metrics = await latestSessionMetrics((method, params) => {
        request.signal.throwIfAborted();
        return callHub(serverUrl, method, { cascadeId: id, ...params }, request);
      });
      if (request.signal.aborted || status.authStatus !== auth || server.getServerUrl() !== serverUrl) return;
      sessionMetrics = metrics;
      render();
    } catch {
      if (!request.signal.aborted && status.authStatus === auth) {
        sessionMetrics = null;
        try { render(); } catch {}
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

  function detachRouteView() {
    const subscriptions = routeView?.subscriptions;
    const subscription = routeSubscription;
    routeView = undefined;
    routeSubscription = undefined;
    const index = subscriptions?.indexOf(subscription) ?? -1;
    if (index >= 0) subscriptions.splice(index, 1);
  }

  const onRouteChange = chatApi.handleDidChangeUrl;
  const handleRouteChange = function (view, event) {
    const result = onRouteChange.call(this, view, event);
    if (disposed || view?.type !== 'main' || typeof event?.path !== 'string') return result;
    try {
      const id = event.path.match(/^\/c\/([a-f\d]{8}(?:-[a-f\d]{4}){3}-[a-f\d]{12})$/i)?.[1] ?? '';
      if (id !== routeId || view !== routeView) {
        clearSessionMetrics();
        routeId = '';
        if (!id || view !== routeView) detachRouteView();
        try { render(); } catch {}
        if (id && view !== routeView) {
          const subscription = { dispose() {
            if (routeSubscription !== subscription) return;
            routeView = undefined;
            routeSubscription = undefined;
            routeId = '';
            clearSessionMetrics();
            try { render(); } catch {}
          } };
          view.subscriptions.push(subscription);
          routeSubscription = subscription;
          routeView = view;
        }
        routeId = id;
        queueSessionRefresh(true);
      }
    } catch {}
    return result;
  };

  const onConversationsChange = chatApi.updateAgentStatusContext;
  const handleConversationsChange = function (event) {
    const result = onConversationsChange.call(this, event);
    if (disposed) return result;
    try {
      const active = routeId && event?.conversations?.find(row =>
        (row.cascadeId ?? row.conversationId ?? row.id ?? row.summary?.cascadeId) === routeId)?.summary;
      if (active) {
        const modified = active.lastModifiedTime;
        const revision = [modified?.seconds ?? modified, modified?.nanos, active.stepCount, active.notFullyIdle].join(':');
        if (revision !== sessionRevision) {
          sessionRevision = revision;
          queueSessionRefresh();
        }
      }
    } catch {}
    return result;
  };

  async function refreshQuota() {
    if (disposed || quotaRequest) return;
    const auth = status.authStatus;
    if (!auth?.signedIn) return;
    const request = new AbortController();
    quotaRequest = request;
    try {
      const serverUrl = server.getServerUrl();
      const result = await callHub(serverUrl, 'RetrieveUserQuotaSummary', {}, request);
      if (request.signal.aborted || status.authStatus !== auth || server.getServerUrl() !== serverUrl) return;
      quotas = quotaRows(result);
      render();
    } catch {
      if (!request.signal.aborted && status.authStatus === auth && quotas.length) {
        quotas = [];
        try { render(); } catch {}
      }
    } finally {
      if (quotaRequest === request) {
        quotaRequest = undefined;
        if (status.authStatus !== auth) void refreshQuota();
      }
    }
  }

  const onAuthChange = status.onDidChangeAuthStatus;
  const handleAuthChange = async function (...args) {
    try {
      return await onAuthChange.apply(this, args);
    } finally {
      if (!disposed) {
        clearSessionMetrics();
        quotaRequest?.abort();
        quotaRequest = undefined;
        quotas = [];
        try { render(); } catch {}
        queueSessionRefresh(true);
        void refreshQuota();
      }
    }
  };
  let timer;
  const patch = { dispose() {
    if (disposed) return;
    disposed = true;
    try { detachRouteView(); } catch {}
    routeId = '';
    clearInterval(timer);
    clearSessionMetrics();
    quotaRequest?.abort();
    quotaRequest = undefined;
    if (chatApi.handleDidChangeUrl === handleRouteChange) chatApi.handleDidChangeUrl = onRouteChange;
    if (chatApi.updateAgentStatusContext === handleConversationsChange) chatApi.updateAgentStatusContext = onConversationsChange;
    if (status.onDidChangeAuthStatus === handleAuthChange) status.onDidChangeAuthStatus = onAuthChange;
    quotas = [];
    try { render(); } catch {}
  } };
  if ([onRouteChange, onConversationsChange, onAuthChange].some(callback => typeof callback !== 'function')) return;
  try {
    chatApi.handleDidChangeUrl = handleRouteChange;
    chatApi.updateAgentStatusContext = handleConversationsChange;
    status.onDidChangeAuthStatus = handleAuthChange;
    if (chatApi.handleDidChangeUrl !== handleRouteChange ||
        chatApi.updateAgentStatusContext !== handleConversationsChange ||
        status.onDidChangeAuthStatus !== handleAuthChange) throw Error('Could not register quota callbacks');
    timer = setInterval(refreshQuota, 30_000);
    timer.unref();
    context.subscriptions.push(patch);
  } catch (error) {
    patch.dispose();
    throw error;
  }
  void refreshQuota();
})
