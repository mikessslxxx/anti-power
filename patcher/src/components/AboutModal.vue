<template>
  <AppModal :title="$t('aboutModal.title')" @close="$emit('close')">
    <div class="about-content">
      <div class="about-logo">
        <img src="../assets/logo.png" alt="logo" class="about-icon" />
      </div>

      <h3 class="modal-product-name">Anti-Power</h3>
      <p class="about-version">{{ $t('app.version', { version }) }}</p>

      <p class="about-desc">
        {{ $t('aboutModal.desc') }}
      </p>

      <div class="about-actions">
        <button
          class="about-btn"
          @click="checkUpdate"
          :disabled="!!updateRequest"
        >
          {{ updateRequest ? $t('aboutModal.checking') : $t('aboutModal.checkUpdate') }}
        </button>
        <button class="about-btn" @click="openGitHub(githubUrl)">
          {{ $t('aboutModal.repo') }}
        </button>
      </div>

      <div v-if="updateInfo" ref="updateNotice" class="update-info" role="status">
        <template v-if="updateInfo.hasUpdate">
          <p class="update-available">
            {{ $t('aboutModal.newVersion', { version: updateInfo.latestVersion }) }}
          </p>
          <button class="primary-btn update-btn" @click="openGitHub(githubUrl + '/releases/latest')">
            {{ $t('aboutModal.download') }}
          </button>
        </template>
        <template v-else-if="updateInfo.error">
          <p class="update-error">{{ $t(updateInfo.error) }}</p>
        </template>
        <template v-else>
          <p class="update-latest">{{ $t('aboutModal.latest') }}</p>
        </template>
      </div>
    </div>

    <template #footer>
      <p class="about-copyright">{{ $t('aboutModal.copyright') }}</p>
    </template>
  </AppModal>
</template>

<script setup lang="ts">
import { nextTick, onBeforeUnmount, ref, shallowRef } from 'vue';
import AppModal from './AppModal.vue';
import { useI18n } from 'vue-i18n';
const { t } = useI18n();

const props = defineProps<{
  version: string;
  githubUrl: string;
}>();

defineEmits(['close']);

const updateNotice = ref<HTMLElement | null>(null);
const updateInfo = ref<{ hasUpdate: boolean; latestVersion?: string; error?: string } | null>(null);
const updateRequest = shallowRef<AbortController>();

onBeforeUnmount(() => {
  updateRequest.value?.abort();
  updateRequest.value = undefined;
});

function hasNewerRelease(latest: string, current: string): boolean {
  const [version, prerelease] = current.split('-', 2);
  const available = latest.split('.').map(Number);
  const installed = version.split('.').map(Number);
  for (let i = 0; i < 3; i++) {
    if (available[i] !== installed[i]) return available[i] > installed[i];
  }
  // GitHub's latest release is stable
  return !!prerelease;
}

async function checkUpdate() {
  if (updateRequest.value) return;
  const controller = new AbortController();
  updateRequest.value = controller;
  updateInfo.value = null;
  const timeoutId = setTimeout(() => controller.abort(), 10000);
  try {
    const res = await fetch(`https://api.github.com/repos/mikessslxxx/anti-power/releases/latest`, {
      signal: controller.signal
    });
    if (res.ok) {
      const data = await res.json();
      if (updateRequest.value !== controller) return;
      const latestVersion = data.tag_name?.replace('v', '') || data.name;
      updateInfo.value = {
        hasUpdate: hasNewerRelease(latestVersion, props.version),
        latestVersion
      };
    } else if (updateRequest.value === controller) {
      updateInfo.value = { hasUpdate: false, error: 'aboutModal.checkFailed' };
    }
  } catch (e) {
    if (updateRequest.value !== controller) return;
    console.error(t('aboutModal.error.checkUpdate'), e);
    updateInfo.value = { hasUpdate: false, error: 'aboutModal.networkError' };
  } finally {
    clearTimeout(timeoutId);
    if (updateRequest.value === controller) {
      updateRequest.value = undefined;
      await nextTick();
      updateNotice.value?.scrollIntoView({ block: 'nearest' });
    }
  }
}

async function openGitHub(url: string) {
  const { openUrl } = await import('@tauri-apps/plugin-opener');
  await openUrl(url);
}
</script>

<style scoped>
.about-content {
  display: flex;
  flex-direction: column;
  justify-content: center;
  min-height: 100%;
  text-align: center;
}

.about-logo {
  width: 80px;
  height: 80px;
  margin: 0 auto 18px;
  border-radius: 18px;
  overflow: hidden;
  box-shadow: var(--ag-shadow-lg), 0 0 0 1px rgba(255, 255, 255, 0.05);
  transition: transform var(--transition-normal);
}

.about-logo:hover {
  transform: scale(1.05);
}

.about-icon {
  width: 100%;
  height: 100%;
  object-fit: cover;
}

.about-version {
  color: var(--ag-text-tertiary);
  font-size: 12px;
  font-weight: 500;
  margin: 0 0 16px;
}

.about-desc {
  font-size: 12px;
  color: var(--ag-text-secondary);
  line-height: 1.6;
  margin: 0 0 18px;
}

.about-actions {
  display: flex;
  gap: 8px;
  justify-content: center;
}

.about-btn {
  padding: 9px 16px;
  background: var(--ag-surface-2);
  border: 1px solid var(--ag-border);
  border-radius: var(--radius-md);
  color: var(--ag-text-secondary);
  font-size: 12px;
  font-weight: 500;
  cursor: pointer;
  transition: all var(--transition-fast);
}

.about-btn:hover:not(:disabled) {
  background: var(--ag-surface-3);
  border-color: var(--ag-border-hover);
  color: var(--ag-text);
  transform: translateY(-1px);
}

.about-btn:disabled {
  opacity: 0.35;
  cursor: not-allowed;
}

.update-info {
  margin-top: 20px;
  padding-top: 18px;
  border-top: 1px solid var(--ag-border);
}

.update-available {
  color: var(--ag-success);
  font-size: 13px;
  font-weight: 500;
  margin: 0 0 12px;
}

.update-error {
  color: var(--ag-error);
  font-size: 13px;
}

.update-latest {
  color: var(--ag-text-tertiary);
  font-size: 12px;
  margin: 0;
}

.primary-btn {
  padding: 10px 20px;
  background: var(--ag-accent-gradient);
  border: none;
  border-radius: var(--radius-md);
  color: white;
  font-size: 13px;
  font-weight: 600;
  cursor: pointer;
  transition: all var(--transition-fast);
  position: relative;
}

.primary-btn::before {
  content: '';
  position: absolute;
  top: 0;
  left: 0;
  right: 0;
  height: 50%;
  background: linear-gradient(180deg, rgba(255, 255, 255, 0.15), transparent);
  pointer-events: none;
  border-radius: inherit;
}

.primary-btn:hover {
  transform: translateY(-1px);
  filter: brightness(1.1);
  box-shadow: var(--ag-shadow-accent-lg);
}

.about-copyright {
  text-align: center;
  font-size: 10px;
  color: var(--ag-text-muted);
  margin: 0;
  letter-spacing: 0.01em;
}
</style>
