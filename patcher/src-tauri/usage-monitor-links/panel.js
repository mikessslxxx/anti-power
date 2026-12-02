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
      if (typeof name !== 'string' || /[\\/\x00-\x1f]/.test(name) || name === '.' || name === '..') return 'antipower://plugins';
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
    function sync() {
      const state = telemetryStore.getState();
      const endpoint = state.telemetry?.endpoint;
      const bridge = getWindowBridgeConfig();
      const endpointId = bridge?.endpointId;
      const local = endpointId
        ? endpointId === 'local' ||
          (bridge.isVsCodeHost && endpoint?.id === endpointId && endpoint.isRemote === false)
        : !endpoint?.isRemote;
      link.hidden = !local;
      if (local) link.setAttribute('href', session ? targetForSession(state, bridge) : 'antipower://plugins');
      else link.removeAttribute('href');
    }
    sync();
    onCleanup(telemetryStore.subscribe(st => [st.telemetry, st.selectedConversationId, st.hostRouteConversationId], sync, { immediate: false }));
    link.addEventListener('click', async event => {
      sync();
      if (link.hidden) {
        event.preventDefault();
        return;
      }
      if (!window.sidecar?.fetch && !getWindowBridgeConfig()) return;
      event.preventDefault();
      try {
        await callSidecarApi('/api/open-anti-power', { method: 'POST', body: { url: link.getAttribute('href') } });
        link.textContent = 'Anti-Power';
      } catch (err) {
        link.textContent = 'Anti-Power · ' + err.message;
      }
    });
    if (session) parent.insertBefore(link, parent.firstChild);
    else parent.appendChild(link);
  }
  addLink(header, true);
  addLink(settings, false);
} catch (error) {
  console.warn('Anti-Power links', error);
}
