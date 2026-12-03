// Mounted once per panel, including panels rendered inside a shadow root
try {
  const header = shellEl.querySelector('.session-right') || shellEl.querySelector('header');
  const settings = shellEl.querySelector('.cloud-actions-row') || shellEl.querySelector('.settings-view-root');
  function targetForSession(state, bridge) {
    const telemetry = state.telemetry;
    const active = telemetry?.activeConversation;
    const hostId = state.hostRouteConversationId;
    const id = state.selectedConversationId || hostId || active?.cascadeId;
    const row = telemetry?.conversations?.find(item => item.cascadeId === id) ||
      (active?.cascadeId === id ? active : null);
    const inVsCodeChat = id === hostId && bridge?.isVsCodeHost && !bridge.forceTopbarMode;
    const source = row?.appSource || '';
    // Upstream uses "ide" for both VS Code and the old Antigravity IDE
    const client = inVsCodeChat && (!source || source === 'ide') ? 'vscode' : source;
    const providers = { cli: 'agy', standalone: 'antigravity', vscode: 'vscode' };
    const provider = Object.hasOwn(providers, client) ? providers[client] : '';
    if ((client && !provider) ||
        !/^[a-f\d]{8}(?:-[a-f\d]{4}){3}-[a-f\d]{12}$/i.test(id || '')) return 'antipower://plugins';
    let profile = '';
    if (provider === 'agy' && row?.profile) {
      const name = row.profile;
      if (typeof name !== 'string' || /[\\/\x00-\x1f\x7f]/.test(name) || name === '.' || name === '..') return 'antipower://plugins';
      try { profile = '?profile=' + encodeURIComponent(name); }
      catch { return 'antipower://plugins'; }
    }
    return 'antipower://session/' + (provider ? provider + '/' : '') + id + profile;
  }
  function addLink(parent, session) {
    if (!parent) return;
    const link = document.createElement('a');
    link.className = 'btn-secondary';
    link.textContent = 'Anti-Power';
    let unsubscribe;
    let disposed = false;
    let click = 0;
    function sync() {
      if (disposed) return;
      try {
        const state = telemetryStore.getState();
        const endpoint = state.telemetry?.endpoint;
        const bridge = getWindowBridgeConfig();
        const endpointId = bridge?.endpointId;
        const local = endpointId
          ? endpointId === 'local' ||
            (bridge.isVsCodeHost && endpoint?.id === endpointId && endpoint.isRemote === false)
          : !endpoint?.isRemote;
        if (local) {
          link.setAttribute('href', session ? targetForSession(state, bridge) : 'antipower://plugins');
          link.hidden = false;
          return bridge;
        }
      } catch {}
      link.hidden = true;
      link.removeAttribute('href');
    }
    async function open(event) {
      const bridge = sync();
      if (disposed || link.hidden) {
        event.preventDefault();
        return;
      }
      if (!window.sidecar?.fetch && !bridge) return;
      event.preventDefault();
      const current = ++click;
      try {
        await callSidecarApi('/api/open-anti-power', { method: 'POST', body: { url: link.getAttribute('href') } });
        if (!disposed && current === click) link.textContent = 'Anti-Power';
      } catch (err) {
        if (!disposed && current === click) {
          const detail = err && typeof err === 'object' && typeof err.message === 'string' && err.message ? err.message : String(err);
          link.textContent = 'Anti-Power · ' + detail;
        }
      }
    }
    function dispose() {
      if (disposed) return;
      disposed = true;
      link.removeEventListener('click', open);
      try { unsubscribe?.(); }
      finally { link.remove(); }
    }
    try {
      sync();
      if (session) parent.insertBefore(link, parent.firstChild);
      else parent.appendChild(link);
      link.addEventListener('click', open);
      unsubscribe = telemetryStore.subscribe(st => [st.telemetry, st.selectedConversationId, st.hostRouteConversationId], sync, { immediate: false });
      onCleanup(dispose);
    } catch (error) {
      dispose();
      throw error;
    }
  }
  addLink(header, true);
  addLink(settings, false);
} catch (error) {
  console.warn('Anti-Power links', error);
}
