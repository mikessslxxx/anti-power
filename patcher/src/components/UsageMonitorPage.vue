<template>
  <AppPage :title="$t('pluginModal.title')" :busy="busy" :loading="loading" @refresh="refreshStatus">
    <div class="um-scroll" :aria-busy="loading">
      <div aria-live="polite" class="um-feedback-list">
        <p v-if="status?.foreign" class="um-feedback um-error">{{ $t('pluginModal.foreign') }}</p>
        <p v-if="statusError" class="um-feedback um-error">{{ statusError }}</p>
        <p v-if="message" class="um-feedback" :class="{ 'um-error': messageIsError }">{{ message }}</p>
      </div>

      <div class="um-group">
        <PluginRow title="Antigravity Usage &amp; Speed Monitor" :description="$t('pluginModal.desc')">
          <template #state>
            <span v-if="status?.foreign" class="um-state um-state-error">{{ $t('pluginModal.foreignShort') }}</span>
            <span v-else-if="status?.installedVersion" class="um-state um-state-ok">v{{ status.installedVersion }}</span>
            <span v-else-if="status" class="um-state">{{ $t('pluginModal.notInstalled') }}</span>
          </template>
          <template #details>
            <i18n-t keypath="pluginModal.source" scope="global" tag="p" class="um-row-desc">
              <template #github><a :href="releaseUrl" @click.prevent="openReleasePage">GitHub</a></template>
            </i18n-t>
          </template>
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
        </PluginRow>

        <PluginRow :title="$t('pluginModal.location')">
          <template #details>
            <p class="um-row-desc um-path" :title="status?.path">{{ status?.path ?? '—' }}</p>
          </template>
          <div v-if="status?.installedVersion" class="um-row-side">
            <RevealFileButton :path="status.path" />
          </div>
        </PluginRow>

        <PluginRow title="Antigravity App" :description="$t('pluginModal.enable')">
          <template #details>
            <p v-if="showLauncher" class="um-row-desc">{{ $t('pluginModal.launchHint') }}</p>
          </template>
          <div v-if="showLauncher" class="um-row-side">
            <button class="um-btn" :disabled="!canLaunch" @click="launch">{{ $t('pluginModal.launch') }}</button>
          </div>
        </PluginRow>
      </div>

      <template v-if="status && !status.vscodePatches.length">
        <h2 class="um-group-title">{{ $t('pluginModal.vscodeSection', { host: 'VS Code' }) }}</h2>
        <div class="um-group um-row">
          <p class="um-row-desc">{{ $t('pluginModal.noVscode') }}</p>
        </div>
      </template>
      <template v-for="patch in status?.vscodePatches" :key="String(patch.insiders)">
        <h2 class="um-group-title">
          {{ $t('pluginModal.vscodeSection', { host: patch.insiders ? 'VS Code Insiders' : 'VS Code' }) }}
          <span class="um-row-meta">Antigravity v{{ patch.version }}</span>
        </h2>
        <PluginRow
          class="um-group" heading="h3" :title="$t('pluginModal.statusBar')"
          :description="patch.available ? $t('pluginModal.vscodePatchHint')
            : $t('pluginModal.vscodePatchUnsupported', { versions: patch.supportedVersions.join(' / ') })"
        >
          <template #state>
            <span :class="['um-state', patchState(patch).tone]">{{ $t(patchState(patch).label) }}</span>
          </template>
          <div v-if="patch.available || patch.enabled" class="um-row-side">
            <button v-if="patch.available && patch.needsUpdate" class="um-btn primary" :disabled="busy" @click="setQuotaPatch(patch, true)">
              {{ $t('pluginModal.vscodeUpdatePatch') }}
            </button>
            <button class="um-btn" :disabled="busy" @click="setQuotaPatch(patch, !patch.enabled)">
              {{ $t(patch.enabled ? 'pluginModal.vscodeRestore' : 'pluginModal.vscodePatch') }}
            </button>
          </div>
        </PluginRow>
      </template>
    </div>
  </AppPage>
</template>

<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue';
import { invoke } from '@tauri-apps/api/core';
import { isMac, openUrl } from '../platform';
import { useConfirm } from '../useConfirm';
import { useI18n } from 'vue-i18n';
import AppPage from './AppPage.vue';
import PluginRow from './PluginRow.vue';
import RevealFileButton from './RevealFileButton.vue';

interface PluginStatus {
  path: string;
  installedVersion: string | null;
  macosLauncher: boolean;
  foreign: boolean;
  savedFolder: string | null;
  vscodePatches: VsCodePatch[];
  linkPatchOutdated: boolean;
  linksSkipped: boolean;
}

interface VsCodePatch {
  version: string;
  supportedVersions: string[];
  insiders: boolean;
  available: boolean;
  enabled: boolean;
  needsUpdate: boolean;
}

const confirmAction = useConfirm();
const props = defineProps<{ active: boolean }>();
const emit = defineEmits<{ installed: [version: string | null | undefined] }>();
const { t } = useI18n();
const releaseUrl = 'https://github.com/yuhuan-dev/antigravity-usage-monitor/releases/latest';

const status = ref<PluginStatus | null>(null);
const statusError = ref('');
const loading = ref(false);
const changing = ref(false);
defineExpose({ changing });
const busy = computed(() => loading.value || changing.value);
const showLauncher = computed(() => status.value?.macosLauncher ?? isMac);
const canLaunch = computed(() => !busy.value && !!status.value?.macosLauncher && !!status.value.installedVersion && !status.value.foreign);
const message = ref('');
const messageIsError = ref(false);
let disposed = false;

onBeforeUnmount(() => { disposed = true; });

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

function openReleasePage() {
  return openUrl(releaseUrl).catch(error => report(String(error), true));
}

async function readStatus() {
  loading.value = true;
  statusError.value = '';
  try {
    status.value = await invoke<PluginStatus>('plugin_status');
  } catch (error) {
    status.value = null;
    statusError.value = String(error);
  } finally {
    loading.value = false;
  }
}

function refreshStatus() {
  if (!busy.value && !disposed) return readStatus();
}

async function runAction<T>(action: () => Promise<T>, onSuccess: (result: T) => void) {
  if (busy.value || disposed) return;
  changing.value = true;
  try {
    onSuccess(await action());
  } catch (error) {
    report(String(error), true);
    if (!disposed) await readStatus();
  } finally {
    changing.value = false;
  }
}

function changePlugin(action: () => Promise<PluginStatus | undefined>, done = '') {
  return runAction(() => {
    report('');
    return action();
  }, current => {
    if (!current) return;
    statusError.value = '';
    status.value = current;
    report(
      current.savedFolder
        ? t('pluginModal.savedFolder', { path: current.savedFolder })
        : current.linksSkipped
          ? t('pluginModal.linksSkipped')
          : done
    );
  });
}

// Read the status once at startup for the sidebar, then on every visit
watch(() => props.active, (active, previous) => {
  if (active || previous === undefined) void refreshStatus();
}, { immediate: true });

async function launch() {
  if (!canLaunch.value) return;
  await runAction(() => invoke<boolean>('launch_antigravity'), started => {
    report(t(started ? 'pluginModal.launched' : 'pluginModal.quitFirst'));
  });
}

function setQuotaPatch({ insiders, version }: VsCodePatch, enabled: boolean) {
  return changePlugin(() => invoke<PluginStatus>('set_vscode_quota_patch', { insiders, version, enabled }), t('pluginModal.vscodeReload'));
}

function install() {
  return changePlugin(() => invoke<PluginStatus>('install_plugin'));
}

function refreshLinks() {
  return changePlugin(() => invoke<PluginStatus>('refresh_plugin_links'), t('pluginModal.linksRefreshed'));
}

function uninstall() {
  return changePlugin(async () => {
    const prompt = t('pluginModal.uninstallConfirm')
      + (showLauncher.value ? '\n\n' + t('pluginModal.menuBarUninstall') : '');
    if (await confirmAction(prompt, t('pluginModal.title'), t('pluginModal.uninstall'))) {
      return invoke<PluginStatus>('uninstall_plugin');
    }
  }, t('pluginModal.uninstalled'));
}
</script>

<style scoped>
.um-row-meta {
  font-size: 11.5px;
  font-weight: 400;
  color: var(--ag-text-tertiary);
}

.um-row-desc a {
  color: var(--ag-accent);
  text-underline-offset: 2px;
}

.um-row-side {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  margin-inline-start: auto;
}

.um-state-muted { color: var(--ag-text-muted); }

.um-feedback-list {
  display: contents;
}
</style>
