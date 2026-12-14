<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue';
import { invoke } from '@tauri-apps/api/core';
import { ask } from '@tauri-apps/plugin-dialog';
import { useI18n } from 'vue-i18n';
import PluginPage from './PluginPage.vue';

type GuardMode = 'readOnly' | 'gentle' | 'strict';
export type GuardStatus = GuardMode | 'legacy' | 'conflict';

interface LogReport {
  count: number;
  largest: number;
  large: { path: string; bytes: number; changed: boolean }[];
  warnings: string[];
}

const props = defineProps<{ active: boolean }>();
const emit = defineEmits<{ status: [status: GuardStatus | undefined]; find: [id: string] }>();
const { t, locale } = useI18n();

const status = ref<GuardStatus>();
const busy = ref(false);
defineExpose({ busy });
const error = ref('');
const removed = ref(false);
const available = computed(() => !!status.value && status.value !== 'conflict');
const installed = computed(() => available.value && status.value !== 'readOnly');

const scanning = ref(false);
const report = ref<LogReport>();
const scanError = ref('');
const changed = computed(() => report.value?.large.some(log => log.changed));

let disposed = false;
onBeforeUnmount(() => { disposed = true; });

function findSession(path: string) {
  const id = path.split(/[\\/]/).slice(-4)[0];
  if (id) emit('find', id.toLowerCase());
}

function size(bytes: number) {
  const units = ['B', 'KiB', 'MiB', 'GiB', 'TiB'];
  let i = 0;
  while (bytes >= 1024 && i < units.length - 1) {
    bytes /= 1024;
    i++;
  }
  return bytes.toLocaleString(locale.value, { maximumFractionDigits: 1 }) + ' ' + units[i];
}

async function plugin(mode?: GuardMode) {
  const expected = status.value;
  if (busy.value || disposed || (mode && (!available.value || mode === expected))) return;
  busy.value = true;
  error.value = '';
  try {
    if (mode === 'strict') {
      const confirmed = await ask(t('logGuard.confirmStrict'), {
        title: t('logGuard.strict'),
        kind: 'warning',
        okLabel: t('logGuard.enableStrict'),
        cancelLabel: t('sessionViewer.cancel'),
      });
      if (!confirmed || disposed) return;
    }
    status.value = mode
      ? await invoke<GuardStatus>('set_log_guard', { expected, mode })
      : await invoke<GuardStatus>('log_guard_status');
    removed.value = mode === 'readOnly' && status.value === 'readOnly';
  } catch (e) {
    status.value = undefined;
    error.value = String(e);
  } finally {
    busy.value = false;
  }
}

async function scan() {
  if (scanning.value) return;
  scanning.value = true;
  scanError.value = '';
  try {
    report.value = await invoke<LogReport>('scan_task_logs');
  } catch (e) {
    report.value = undefined;
    scanError.value = String(e);
  } finally {
    scanning.value = false;
  }
}

function refresh() {
  void plugin();
  void scan();
}

watch(status, value => emit('status', value));
watch(() => props.active, (active, previous) => {
  if (active) refresh();
  else if (previous === undefined) void plugin();
}, { immediate: true });
</script>

<template>
  <PluginPage :title="t('logGuard.title')" :busy="busy || scanning" :loading="scanning" @refresh="refresh">
    <div class="um-scroll">
      <p v-if="error || status === 'conflict'" class="um-feedback um-error" role="alert">{{ error || t('logGuard.preserve') }}</p>

      <div class="um-group">
        <div class="um-row">
          <div class="um-row-main">
            <h2 class="um-row-title">
              Anti-Power Task Log Guard
              <span v-if="status" class="um-state" role="status" :class="{
                'um-state-ok': status === 'gentle' || status === 'strict',
                'um-state-warn': status === 'legacy' || status === 'conflict',
              }">
                {{ t('logGuard.' + status) }}
              </span>
            </h2>
            <p v-if="status === 'readOnly'" class="um-row-desc">{{ t(removed ? 'logGuard.removed' : 'logGuard.description') }}</p>
            <p v-if="installed" class="um-row-desc">{{ t(status === 'legacy' ? 'logGuard.legacyHint' : 'logGuard.verify') }}</p>
            <code class="um-row-desc um-path">~/.gemini/config/plugins/anti-power-log-guard</code>
          </div>
          <button v-if="installed" class="um-btn danger" :disabled="busy" @click="plugin('readOnly')">
            {{ t('logGuard.uninstall') }}
          </button>
        </div>
        <div class="um-row">
          <div class="um-row-main">
            <h2 class="um-row-title">
              {{ t('logGuard.gentle') }}
              <span class="um-state um-state-ok">{{ t('logGuard.recommended') }}</span>
            </h2>
            <p class="um-row-desc">{{ t('logGuard.gentleHint') }}</p>
          </div>
          <button v-if="status !== 'gentle'" class="um-btn primary" :disabled="busy || !available" @click="plugin('gentle')">
            {{ t(installed ? 'logGuard.switchGentle' : 'logGuard.install') }}
          </button>
        </div>
        <div class="um-row">
          <div class="um-row-main">
            <h2 class="um-row-title">{{ t('logGuard.strict') }}</h2>
            <p class="um-row-desc">{{ t('logGuard.strictHint') }}</p>
          </div>
          <button v-if="status !== 'strict'" class="um-btn" :disabled="busy || !available" @click="plugin('strict')">
            {{ t('logGuard.enableStrict') }}
          </button>
        </div>
      </div>

      <h2 class="um-group-title">{{ t('logGuard.logs') }}</h2>
      <section class="um-group" aria-live="polite" :aria-busy="scanning">
        <p v-if="scanning" class="um-row um-row-desc">{{ t('logGuard.scanning') }}</p>
        <p v-else-if="scanError" class="um-row um-row-desc um-state-error">{{ scanError }}</p>
        <template v-else-if="report">
          <div class="um-row">
            <div class="um-row-main">
              <h3 class="um-row-title">{{ t('logGuard.summary', { count: report.count, largest: size(report.largest) }) }}</h3>
              <p v-if="changed" class="um-row-desc um-state-warn">{{ t('logGuard.changedHint') }}</p>
              <p v-else-if="report.large.length" class="um-row-desc">{{ t('logGuard.staticHint') }}</p>
              <p v-else-if="!report.warnings.length" class="um-row-desc">{{ t('logGuard.smallHint') }}</p>
            </div>
          </div>
          <div v-for="log in report.large" :key="log.path" class="um-row">
            <div class="um-row-main">
              <h3 class="um-row-title">
                {{ size(log.bytes) }}
                <span class="um-state" :class="{ 'um-state-warn': log.changed }">{{ t(log.changed ? 'logGuard.changed' : 'logGuard.unchanged') }}</span>
              </h3>
              <code class="um-row-desc um-path">~/{{ log.path }}</code>
            </div>
            <button class="um-btn" @click="findSession(log.path)">{{ t('logGuard.find') }}</button>
          </div>
          <div v-if="report.warnings.length" class="um-row">
            <details class="um-row-desc">
              <summary class="um-state-warn">{{ t('logGuard.partial') }}</summary>
              <p v-for="warning in report.warnings" :key="warning" class="selectable">{{ warning }}</p>
            </details>
          </div>
        </template>
      </section>
    </div>
  </PluginPage>
</template>

<style scoped>
summary { cursor: pointer; }
</style>
