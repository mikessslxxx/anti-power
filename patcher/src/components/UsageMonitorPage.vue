<template>
  <section class="um-page" aria-labelledby="um-title">
    <header class="um-header">
      <h1 id="um-title" class="um-title">{{ $t('pluginModal.title') }}</h1>
      <button class="um-btn" :disabled="busy" @click="refreshStatus">
        <svg :class="{ spinning: loading }" viewBox="0 0 16 16" aria-hidden="true"><path d="M13.25 8A5.25 5.25 0 1 1 11.7 4.3" /><path d="M13.25 2.5v2.75H10.5" /></svg>
        <span>{{ $t('sessionViewer.refresh') }}</span>
      </button>
    </header>

    <div class="um-scroll" :aria-busy="loading">
      <div aria-live="polite" class="um-feedback-list">
        <p v-if="status?.foreign" class="um-feedback um-error">{{ $t('pluginModal.foreign') }}</p>
        <p v-if="statusError" class="um-feedback um-error">{{ statusError }}</p>
        <p v-if="message" class="um-feedback" :class="{ 'um-error': messageIsError }">{{ message }}</p>
      </div>

      <div class="um-group">
        <div class="um-row">
          <div class="um-row-main">
            <h2 class="um-row-title">
              Antigravity Usage &amp; Speed Monitor
              <span v-if="status?.foreign" class="um-state um-state-error">{{ $t('pluginModal.foreignShort') }}</span>
              <span v-else-if="status?.installedVersion" class="um-state um-state-ok">v{{ status.installedVersion }}</span>
              <span v-else-if="status" class="um-state">{{ $t('pluginModal.notInstalled') }}</span>
            </h2>
            <p class="um-row-desc">{{ $t('pluginModal.desc') }}</p>
            <i18n-t keypath="pluginModal.source" scope="global" tag="p" class="um-row-desc">
              <template #github><a :href="releaseUrl" @click.prevent="openReleasePage">GitHub</a></template>
            </i18n-t>
          </div>
          <div class="um-row-side">
            <button v-if="!status?.installedVersion" class="um-btn primary" :disabled="busy || !status || status.foreign" @click="install">
              {{ $t('pluginModal.install') }}
            </button>
            <button v-if="status?.linkPatchOutdated" class="um-btn" :disabled="busy" @click="refreshLinks">
              {{ $t('pluginModal.refreshLinks') }}
            </button>
            <button v-if="status?.installedVersion" class="um-btn danger" :disabled="busy" @click="uninstall">
              {{ $t('pluginModal.uninstall') }}
            </button>
          </div>
        </div>

        <div class="um-row">
          <div class="um-row-main">
            <h2 class="um-row-title">{{ $t('pluginModal.location') }}</h2>
            <p class="um-row-desc um-path" :title="status?.path">{{ status?.path ?? '—' }}</p>
          </div>
          <div v-if="status?.installedVersion" class="um-row-side">
            <button
              class="um-icon-btn"
              :title="$t('sessionViewer.revealFile')"
              :aria-label="$t('sessionViewer.revealFile')"
              @click="reveal(status.path)"
            >
              <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M9.5 2.75h3.75V6.5M13.25 2.75 8 8M11.75 9.5v2.75c0 .55-.45 1-1 1h-7c-.55 0-1-.45-1-1v-7c0-.55.45-1 1-1H6.5" /></svg>
            </button>
          </div>
        </div>

        <div class="um-row">
          <div class="um-row-main">
            <h2 class="um-row-title">Antigravity App</h2>
            <p class="um-row-desc">{{ $t('pluginModal.enable') }}</p>
            <p v-if="showLauncher" class="um-row-desc">{{ $t('pluginModal.launchHint') }}</p>
          </div>
          <div v-if="showLauncher" class="um-row-side">
            <button class="um-btn" :disabled="!canLaunch" @click="launch">{{ $t('pluginModal.launch') }}</button>
          </div>
        </div>
      </div>

      <h2 class="um-group-title">{{ $t('pluginModal.vscodeSection') }}</h2>
      <div class="um-group">
        <div v-if="status && !status.vscodePatches.length" class="um-row">
          <p class="um-row-desc">{{ $t('pluginModal.noVscode') }}</p>
        </div>
        <div v-for="patch in status?.vscodePatches" :key="String(patch.insiders)" class="um-row">
          <div class="um-row-main">
            <h2 class="um-row-title">
              {{ patch.insiders ? 'VS Code Insiders' : 'VS Code' }}
              <span class="um-row-meta">Antigravity v{{ patch.version }}</span>
              <span :class="['um-state', patchState(patch).tone]">{{ $t(patchState(patch).label) }}</span>
            </h2>
            <p v-if="patch.available" class="um-row-desc">{{ $t('pluginModal.vscodePatchHint') }}</p>
            <p v-else class="um-row-desc">{{ $t('pluginModal.vscodePatchUnsupported', { version: patch.supportedVersion }) }}</p>
          </div>
          <div class="um-row-side">
            <button v-if="status?.vscodeOverlay" class="um-btn" :disabled="busy" @click="launchVsCode(patch.insiders)">
              {{ $t('pluginModal.vscodeLaunch') }}
            </button>
            <button v-if="patch.available && patch.needsUpdate" class="um-btn primary" :disabled="busy" @click="setQuotaPatch(patch, true)">
              {{ $t('pluginModal.vscodeUpdatePatch') }}
            </button>
            <button v-if="patch.available || patch.enabled" class="um-btn" :disabled="busy" @click="setQuotaPatch(patch, !patch.enabled)">
              {{ $t(patch.enabled ? 'pluginModal.vscodeRestore' : 'pluginModal.vscodePatch') }}
            </button>
          </div>
        </div>
      </div>
    </div>
  </section>
</template>

<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import { invoke } from '@tauri-apps/api/core';
import { ask } from '@tauri-apps/plugin-dialog';
import { useI18n } from 'vue-i18n';

interface PluginStatus {
  path: string;
  installedVersion: string | null;
  macosLauncher: boolean;
  foreign: boolean;
  savedFolder: string | null;
  vscodePatches: VsCodePatch[];
  vscodeOverlay: boolean;
  linkPatchOutdated: boolean;
  linksSkipped: boolean;
}

interface VsCodePatch {
  version: string;
  supportedVersion: string;
  insiders: boolean;
  available: boolean;
  enabled: boolean;
  needsUpdate: boolean;
}

const props = defineProps<{ active: boolean }>();
const emit = defineEmits<{ installed: [version: string | null | undefined] }>();
const { t } = useI18n();
const releaseUrl = 'https://github.com/yuhuan-dev/antigravity-usage-monitor/releases/latest';

const status = ref<PluginStatus | null>(null);
const statusError = ref('');
const loading = ref(false);
const changing = ref(false);
const busy = computed(() => loading.value || changing.value);
const showLauncher = computed(() => status.value?.macosLauncher ?? navigator.platform.toLowerCase().includes('mac'));
const canLaunch = computed(() => !busy.value && !!status.value?.macosLauncher && !!status.value.installedVersion && !status.value.foreign);
const message = ref('');
const messageIsError = ref(false);
let statusRequest = 0;

watch(status, current => {
  emit('installed', current ? (current.foreign ? null : current.installedVersion) : undefined);
});

function patchState(patch: VsCodePatch) {
  if (patch.enabled && patch.needsUpdate) return { label: 'pluginModal.patchOutdated', tone: 'um-state-warn' };
  if (patch.enabled) return { label: 'pluginModal.patchEnabled', tone: 'um-state-ok' };
  if (patch.available) return { label: 'pluginModal.patchDisabled', tone: '' };
  return { label: 'pluginModal.patchUnsupported', tone: 'um-state-muted' };
}

function report(text: string, isError = false) {
  message.value = text;
  messageIsError.value = isError;
}

async function reveal(path: string) {
  try {
    const { revealItemInDir } = await import('@tauri-apps/plugin-opener');
    await revealItemInDir(path);
  } catch {
    // The path may no longer exist
  }
}

async function openReleasePage() {
  try {
    const { openUrl } = await import('@tauri-apps/plugin-opener');
    await openUrl(releaseUrl);
  } catch (error) {
    report(String(error), true);
  }
}

async function refreshStatus() {
  const request = ++statusRequest;
  loading.value = true;
  statusError.value = '';
  try {
    const current = await invoke<PluginStatus>('plugin_status');
    if (request === statusRequest) status.value = current;
  } catch (error) {
    if (request === statusRequest) {
      status.value = null;
      statusError.value = String(error);
    }
  } finally {
    if (request === statusRequest) loading.value = false;
  }
}

async function run(action: () => Promise<PluginStatus | undefined>, done = '') {
  if (busy.value) return;
  changing.value = true;
  report('');
  try {
    const current = await action();
    if (!current) return;
    // A pending status read may have started before the operation changed the installation
    statusRequest++;
    loading.value = false;
    statusError.value = '';
    status.value = current;
    report(
      current.savedFolder
        ? t('pluginModal.savedFolder', { path: current.savedFolder })
        : current.linksSkipped
          ? t('pluginModal.linksSkipped')
          : done
    );
  } catch (error) {
    report(String(error), true);
    await refreshStatus();
  } finally {
    changing.value = false;
  }
}

// Read the status once at startup for the sidebar, then on every visit
watch(
  () => props.active,
  (active, wasActive) => {
    if (!active && wasActive !== undefined) return;
    if (active) report('');
    void refreshStatus();
  },
  { immediate: true }
);

async function launch() {
  if (!canLaunch.value) return;
  await runLauncher(() => invoke('launch_antigravity'), 'pluginModal.launched', 'pluginModal.quitFirst');
}

function launchVsCode(insiders: boolean) {
  return runLauncher(() => invoke('launch_vscode_overlay', { insiders }), 'pluginModal.vscodeLaunched', 'pluginModal.vscodeQuitFirst');
}

async function runLauncher(action: () => Promise<boolean>, launching: string, quitFirst: string) {
  if (busy.value) return;
  changing.value = true;
  try {
    const started = await action();
    report(t(started ? launching : quitFirst));
  } catch (error) {
    report(String(error), true);
    await refreshStatus();
  } finally {
    changing.value = false;
  }
}

function setQuotaPatch({ insiders, version }: VsCodePatch, enabled: boolean) {
  return run(() => invoke<PluginStatus>('set_vscode_quota_patch', { insiders, version, enabled }), t('pluginModal.vscodeReload'));
}

function install() {
  return run(() => invoke<PluginStatus>('install_plugin'));
}

function refreshLinks() {
  return run(() => invoke<PluginStatus>('refresh_plugin_links'), t('pluginModal.linksRefreshed'));
}

function uninstall() {
  return run(async () => {
    const confirmed = await ask(t('pluginModal.uninstallConfirm'), {
      title: t('pluginModal.title'),
      kind: 'warning',
      okLabel: t('pluginModal.uninstall'),
      cancelLabel: t('sessionViewer.cancel'),
    });
    if (confirmed) return invoke<PluginStatus>('uninstall_plugin');
  }, t('pluginModal.uninstalled'));
}
</script>

<style scoped>
.um-page {
  display: flex;
  flex-direction: column;
  gap: 12px;
  min-height: 0;
  min-width: 0;
}

.um-page svg {
  fill: none;
  stroke: currentColor;
  stroke-width: 1.4;
  stroke-linecap: round;
  stroke-linejoin: round;
  flex-shrink: 0;
}

.um-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  flex-shrink: 0;
}

.um-title {
  font-size: 17px;
  line-height: 32px;
  font-weight: 650;
  letter-spacing: -0.01em;
  color: var(--ag-text-strong);
}

.um-scroll {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  display: flex;
  flex-direction: column;
  gap: 10px;
  /* Room for group shadows inside the scroll area */
  margin: -4px;
  padding: 4px;
}

.um-group {
  flex-shrink: 0;
  border-radius: var(--radius-lg);
  background: var(--ag-surface);
  box-shadow: var(--ag-shadow-card), inset 0 0 0 1px var(--ag-border);
}

.um-group-title {
  margin: 8px 0 -2px 4px;
  font-size: 12px;
  font-weight: 600;
  color: var(--ag-text-tertiary);
}

.um-row {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 10px 16px;
  padding: 13px 16px;
}

.um-row + .um-row {
  border-top: 1px solid var(--ag-border);
}

.um-row-main {
  flex: 1 1 260px;
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.um-row-title {
  display: flex;
  align-items: baseline;
  flex-wrap: wrap;
  gap: 2px 10px;
  font-size: 13px;
  font-weight: 600;
  color: var(--ag-text-strong);
}

.um-row-meta {
  font-size: 11.5px;
  font-weight: 400;
  color: var(--ag-text-tertiary);
}

.um-row-desc {
  overflow-wrap: anywhere;
  font-size: 12px;
  line-height: 1.55;
  color: var(--ag-text-secondary);
}

.um-row-desc a {
  color: var(--ag-accent);
  text-underline-offset: 2px;
}

.um-path {
  font-family: var(--ag-font-mono);
  font-size: 11.5px;
  user-select: text;
}

.um-row-side {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  margin-inline-start: auto;
}

.um-state {
  font-size: 11.5px;
  font-weight: 500;
  color: var(--ag-text-tertiary);
}

.um-state-ok { color: var(--ag-success); }
.um-state-warn { color: var(--ag-warning); }
.um-state-error { color: var(--ag-error); }
.um-state-muted { color: var(--ag-text-muted); }

.um-feedback-list {
  display: contents;
}

.um-feedback {
  flex-shrink: 0;
  padding: 9px 14px 9px 16px;
  border-radius: var(--radius-md);
  background: var(--ag-bronze-subtle);
  box-shadow: inset 3px 0 0 var(--ag-bronze);
  color: var(--ag-text-strong);
  font-size: 12.5px;
  overflow-wrap: anywhere;
  animation: fadeIn 0.2s ease-out;
}

.um-error {
  background: var(--ag-error-subtle);
  box-shadow: inset 3px 0 0 var(--ag-error);
}

.um-btn {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  height: 30px;
  padding: 0 13px;
  border-radius: var(--radius-pill);
  background: var(--ag-surface);
  box-shadow: inset 0 0 0 1px var(--ag-border-hover);
  font-size: 12.5px;
  font-weight: 500;
  color: var(--ag-text-strong);
  white-space: nowrap;
  cursor: pointer;
  transition: background var(--transition-fast);
}

.um-header .um-btn {
  height: 32px;
  box-shadow: var(--ag-shadow-card), inset 0 0 0 1px var(--ag-border);
}

.um-btn svg {
  width: 14px;
  height: 14px;
}

.um-btn:hover:not(:disabled) {
  background: var(--ag-surface-2);
}

.um-btn.primary {
  background: var(--ag-accent-solid);
  box-shadow: none;
  color: #fff;
  font-weight: 600;
}

.um-btn.primary:hover:not(:disabled) {
  background: var(--ag-accent-solid-hover);
}

.um-btn.danger {
  box-shadow: inset 0 0 0 1px var(--ag-error-border);
  color: var(--ag-error);
}

.um-btn.danger:hover:not(:disabled) {
  background: var(--ag-error-subtle);
}

.um-btn:disabled {
  opacity: 0.45;
  cursor: not-allowed;
}

.um-icon-btn {
  display: grid;
  place-items: center;
  width: 28px;
  height: 28px;
  border-radius: var(--radius-sm);
  color: var(--ag-text-tertiary);
  cursor: pointer;
}

.um-icon-btn svg {
  width: 14px;
  height: 14px;
}

.um-icon-btn:hover {
  background: var(--ag-hover);
  color: var(--ag-text-strong);
}

.spinning {
  animation: spin 0.9s linear infinite;
}
</style>
