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
  <AppModal v-if="open" :title="$t('aboutModal.title')" :locked="installing" @close="$emit('close')">
    <div class="product">
      <img src="../assets/logo.png" alt="" width="54" height="54" />
      <div>
        <h3>Anti-Power</h3>
        <span>{{ $t('app.version', { version }) }}</span>
      </div>
    </div>
    <p class="description">{{ $t('aboutModal.desc') }}</p>

    <section class="updates" :class="{ ready, failed }" role="status">
      <div class="status-line">
        <svg viewBox="0 0 20 20" aria-hidden="true">
          <path v-if="failed" d="M10 5.5v5m0 3h.01M18 10a8 8 0 1 1-16 0 8 8 0 1 1 16 0Z" />
          <path v-else-if="ready || update.status === 'current'" d="m6.5 10 2.5 2.5L14 7.5M18 10a8 8 0 1 1-16 0 8 8 0 1 1 16 0Z" />
          <path v-else d="M10 2.5V12m-4-4 4 4 4-4M3 12v3a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2v-3" />
        </svg>
        <strong v-if="update.status === 'ready' || update.status === 'manual'">
          {{ $t('aboutModal.' + update.status + 'Version', { version: update.version }) }}
        </strong>
        <strong v-else>{{ $t('aboutModal.' + update.status) }}</strong>
        <span v-if="update.status === 'downloading' && update.percent !== null">{{ update.percent }}%</span>
      </div>
      <progress v-if="update.status === 'downloading'" max="100" :value="update.percent ?? undefined" :aria-label="$t('aboutModal.downloading')" />
      <template v-if="ready">
        <p>{{ $t(busy ? 'aboutModal.busy' : 'aboutModal.onQuit') }}</p>
        <div class="actions">
          <button :disabled="busy" @click="install(false)">{{ $t('aboutModal.quit') }}</button>
          <button class="primary" :disabled="busy" @click="install(true)">{{ $t('aboutModal.restart') }}</button>
        </div>
      </template>
      <div v-else-if="!installing && update.status !== 'checking' && update.status !== 'downloading'" class="actions">
        <button v-if="failed || update.status === 'manual'" @click="openUrl(githubUrl + '/releases/latest')">
          {{ $t('aboutModal.download') }}
        </button>
        <button @click="checkUpdate(true)">{{ $t('aboutModal.checkUpdate') }}</button>
      </div>
    </section>

    <template #footer>
      <div class="footer">
        <span>{{ $t('aboutModal.copyright') }}</span>
        <button :disabled="installing" @click="openUrl(githubUrl)">{{ $t('aboutModal.repo') }} ↗</button>
      </div>
    </template>
  </AppModal>
</template>

<style scoped>
.product, .status-line, .actions, .footer {
  display: flex;
  align-items: center;
  gap: 8px;
}

.product {
  gap: 14px;
  padding-top: 6px;
  font-size: 12px;
  color: var(--ag-text-tertiary);
}

.product img {
  border-radius: 13px;
  box-shadow: var(--ag-shadow-md);
}

.product h3 {
  font-size: 19px;
  font-weight: 650;
  color: var(--ag-text-strong);
}

.description, .updates p {
  font-size: 12px;
  color: var(--ag-text-secondary);
}

.description { margin: 12px 0 16px; }

.updates {
  padding: 14px;
  margin-bottom: 6px;
  border-radius: var(--radius-lg);
  background: var(--ag-surface-2);
}

.status-line {
  font-size: 13px;
  color: var(--ag-text-strong);
}

.status-line strong { flex: 1; font-weight: 600; }
.ready .status-line { color: var(--ag-success); }
.failed .status-line { color: var(--ag-error); }
.updates p { margin-top: 5px; }

.status-line svg {
  width: 17px;
  height: 17px;
  stroke: currentColor;
  fill: none;
  stroke-width: 1.5;
  stroke-linecap: round;
  stroke-linejoin: round;
}

progress {
  display: block;
  margin-top: 10px;
  width: 100%;
  height: 6px;
  accent-color: var(--ag-accent);
  border-radius: var(--radius-pill);
  overflow: hidden;
}

progress[value] { appearance: none; background: var(--ag-border); }
progress[value]::-webkit-progress-bar { background: transparent; }
progress[value]::-webkit-progress-value { background: var(--ag-accent); border-radius: var(--radius-pill); }

.actions { margin-top: 12px; }
button { cursor: pointer; font-size: 12px; font-weight: 550; }
button:disabled { cursor: not-allowed; opacity: 0.55; }

.actions button {
  flex: 1;
  padding: 7px;
  border-radius: var(--radius-md);
  background: var(--ag-surface);
  color: var(--ag-text-strong);
  box-shadow: var(--ag-shadow-sm), inset 0 0 0 1px var(--ag-border);
}

.actions button:hover:not(:disabled) { background: var(--ag-surface-3); }
.actions .primary { background: var(--ag-accent-solid); color: white; }
.actions .primary:hover:not(:disabled) { background: var(--ag-accent-solid-hover); }

.footer {
  justify-content: space-between;
  color: var(--ag-text-tertiary);
  font-size: 11px;
}

.footer button { color: var(--ag-accent); }
.footer button:hover { text-decoration: underline; }
</style>
