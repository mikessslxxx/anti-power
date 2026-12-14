<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue';
import { Channel, invoke } from '@tauri-apps/api/core';
import AppModal from './AppModal.vue';

const props = defineProps<{
  open: boolean;
  busy?: boolean;
  version: string;
  githubUrl: string;
}>();
defineEmits<{ close: [] }>();

type Check = { status: 'idle' | 'current' } | { status: 'manual' | 'ready'; version: string };
type Status = Check | { status: 'checking' | 'installing' | 'checkFailed' | 'downloadFailed' | 'installFailed' }
  | { status: 'downloading'; percent: number | null };

const update = ref<Status>({ status: 'idle' });
const ready = computed(() => update.value.status === 'ready');
const installing = computed(() => update.value.status === 'installing');
const failed = computed(() => update.value.status.endsWith('Failed'));
defineExpose({ ready, installing });

let timer: ReturnType<typeof setInterval>;
onMounted(() => {
  void checkUpdate(false);
  timer = setInterval(() => checkUpdate(false), 6 * 60 * 60 * 1000);
});
onUnmounted(() => clearInterval(timer));

async function openUrl(url: string) {
  const opener = await import('@tauri-apps/plugin-opener');
  await opener.openUrl(url);
}

// Keep the download alive when the user closes About
async function checkUpdate(manual: boolean) {
  if (ready.value || installing.value || ['checking', 'downloading'].includes(update.value.status)) return;
  update.value = { status: 'checking' };
  const progress = new Channel<number | null>();
  progress.onmessage = percent => {
    if (update.value.status === 'checking' || update.value.status === 'downloading') {
      update.value = { status: 'downloading', percent };
    }
  };
  try {
    update.value = await invoke<Check>('check_update', { manual, progress });
  } catch {
    update.value = { status: update.value.status === 'checking' ? 'checkFailed' : 'downloadFailed' };
  }
}

async function install(restart: boolean) {
  if (props.busy || !ready.value) return;
  update.value = { status: 'installing' };
  try {
    await invoke('install_update', { restart });
  } catch {
    update.value = { status: 'installFailed' };
  }
}
</script>

<template>
  <AppModal v-if="open" :title="$t('titleBar.about')" :locked="installing" @close="$emit('close')">
    <header>
      <img src="../assets/logo.png" alt="" width="64" height="64" />
      <h2>Anti-Power</h2>
      <span class="version selectable">v{{ version }}</span>
    </header>

    <section class="updates" :class="{ failed }">
      <div v-if="update.status !== 'idle'" role="status">
        <div class="status-line">
          <span v-if="['checking', 'downloading', 'installing'].includes(update.status)" class="spinner" aria-hidden="true"></span>
          <svg v-else-if="ready || update.status === 'current'" width="15" height="15" viewBox="0 0 16 16" aria-hidden="true">
            <path d="M3 8.2 6.4 11.5 13 4.8" stroke="var(--ag-success)" stroke-linecap="round" stroke-linejoin="round" stroke-width="1.8" fill="none" />
          </svg>
          <span v-if="update.status === 'ready' || update.status === 'manual'">
            {{ $t('aboutModal.' + update.status + 'Version', { version: update.version }) }}
          </span>
          <span v-else>{{ $t('aboutModal.' + update.status) }}</span>
          <span v-if="update.status === 'downloading' && update.percent !== null">{{ update.percent }}%</span>
        </div>
        <progress v-if="update.status === 'downloading'" max="100" :value="update.percent ?? undefined" :aria-label="$t('aboutModal.downloading')" />
        <p v-if="ready">{{ $t(busy ? 'aboutModal.busy' : 'aboutModal.onQuit') }}</p>
      </div>
      <div v-if="ready" class="actions">
        <button :disabled="busy" @click="install(false)">{{ $t('aboutModal.quit') }}</button>
        <button class="primary" :disabled="busy" @click="install(true)">{{ $t('aboutModal.restart') }}</button>
      </div>
      <div v-else-if="failed || update.status === 'manual'" class="actions">
        <button @click="openUrl(githubUrl + '/releases/latest')">{{ $t('aboutModal.download') }}</button>
        <button @click="checkUpdate(true)">{{ $t('aboutModal.checkUpdate') }}</button>
      </div>
      <button v-else-if="update.status === 'idle' || update.status === 'current'" @click="checkUpdate(true)">
        {{ $t('aboutModal.checkUpdate') }}
      </button>
    </section>

    <footer>
      <span>© 2026 Anti-Power · GPL-3.0</span>
      <button :disabled="installing" @click="openUrl(githubUrl)">
        GitHub
        <svg width="12" height="12" viewBox="0 0 12 12" fill="none" aria-hidden="true">
          <path d="M3 9 9 3M3.5 3H9v5.5" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round" />
        </svg>
      </button>
    </footer>
  </AppModal>
</template>

<style scoped>
header {
  display: flex;
  flex-direction: column;
  align-items: center;
}

header img {
  margin-bottom: 14px;
  filter: drop-shadow(0 1px 1px rgba(18, 29, 62, 0.12)) drop-shadow(0 6px 12px rgba(18, 29, 62, 0.18));
}

h2 {
  color: var(--ag-text-strong);
  font-size: 20px;
  font-weight: 650;
  line-height: 1.3;
  letter-spacing: -0.02em;
}

.version {
  margin-top: 6px;
  padding: 0 8px;
  border-radius: var(--radius-pill);
  background: var(--ag-surface-2);
  box-shadow: inset 0 0 0 1px var(--ag-border);
  font-family: var(--ag-font-mono);
  font-size: 11px;
  line-height: 19px;
  color: var(--ag-text-secondary);
}

.updates, .status-line, .actions, footer, footer button {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 6px;
}

.updates {
  min-height: 32px;
  margin: 20px 0 22px;
  gap: 12px;
  flex-wrap: wrap;
  font-size: 12px;
  text-align: center;
  color: var(--ag-text-secondary);
}

.failed .status-line { color: var(--ag-error); }
.updates p { margin-top: 4px; }
.actions { width: 100%; gap: 8px; align-items: stretch; }
.actions button { flex: 1; }

.spinner {
  width: 12px;
  height: 12px;
  border-radius: 50%;
  border: 1.5px solid var(--ag-border-hover);
  border-top-color: var(--ag-accent);
  animation: spin 0.8s linear infinite;
}

progress {
  display: block;
  width: 220px;
  height: 4px;
  margin: 8px auto 0;
  accent-color: var(--ag-accent);
  border-radius: var(--radius-pill);
  overflow: hidden;
}

progress[value] { appearance: none; background: var(--ag-border); }
progress[value]::-webkit-progress-bar { background: transparent; }
progress[value]::-webkit-progress-value { background: var(--ag-accent); }

button { cursor: pointer; font-weight: 500; }
button:disabled { cursor: not-allowed; opacity: 0.5; }

.updates button {
  min-height: 28px;
  padding: 4px 10px;
  border-radius: var(--radius-pill);
  background: var(--ag-surface);
  color: var(--ag-text-strong);
  box-shadow: inset 0 0 0 1px var(--ag-border-hover);
  transition: background var(--transition-fast);
}

.updates button:hover:not(:disabled) { background: var(--ag-hover); }
.updates .primary { background: var(--ag-accent-solid); box-shadow: none; color: white; }
.updates .primary:hover:not(:disabled) { background: var(--ag-accent-solid-hover); }

footer {
  justify-content: space-between;
  padding-top: 12px;
  border-top: 1px solid var(--ag-border);
  color: var(--ag-text-tertiary);
  font-size: 11px;
}

footer button { gap: 2px; color: var(--ag-text-secondary); transition: color var(--transition-fast); }
footer button:hover:not(:disabled) { color: var(--ag-accent); }
</style>
