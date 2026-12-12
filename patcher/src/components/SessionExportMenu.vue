<script setup lang="ts">
import { computed } from 'vue';
import { useI18n } from 'vue-i18n';

const props = defineProps<{
  batch?: boolean;
  disabled: boolean;
  noMessages?: boolean;
  indexOnly?: boolean;
  directory: { path: string; custom: boolean } | null;
  exporting?: boolean;
}>();

const emit = defineEmits<{ choose: [format: string] }>();
const { t } = useI18n();
const label = computed(() => t(props.batch ? 'sessionViewer.batchExport' : 'sessionViewer.exportSession'));

function choose(event: Event) {
  const select = event.currentTarget as HTMLSelectElement;
  const format = select.value;
  select.value = '';
  emit('choose', format);
}
</script>

<template>
  <span class="sv-export-btn" :class="{ batch }" :title="indexOnly ? $t('sessionViewer.exportIndexOnly') : label">
    <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M8 2v7.5m-3-3 3 3 3-3M2.5 10v3.5h11V10" /></svg>
    <span class="label" aria-hidden="true">
      {{ exporting ? $t('sessionViewer.exporting') : batch ? $t('sessionViewer.exportShort') : label }}
    </span>
    <svg class="sv-caret" viewBox="0 0 12 12" aria-hidden="true"><path d="m2.5 4.5 3.5 3.5 3.5-3.5" /></svg>
    <select :disabled="disabled" :aria-label="label" @change="choose">
      <option value="" disabled selected>{{ label }}</option>
      <option value="md" :disabled="indexOnly || noMessages">{{ $t('sessionViewer.exportMarkdown') }}</option>
      <option value="zip" :disabled="indexOnly">{{ $t('sessionViewer.exportArchive') }}</option>
      <optgroup :label="directory ? $t('sessionViewer.exportDestination', { path: directory.path }) : $t('sessionViewer.exportFolder')">
        <option value="folder">{{ $t('sessionViewer.chooseExportFolder') }}</option>
        <option v-if="directory?.custom" value="downloads">{{ $t('sessionViewer.useDownloads') }}</option>
      </optgroup>
    </select>
  </span>
</template>

<style scoped>
svg {
  width: 13px;
  height: 13px;
  fill: none;
  stroke: currentColor;
  stroke-width: 1.4;
  stroke-linecap: round;
  stroke-linejoin: round;
}

@container (max-width: 480px) {
  .sv-export-btn:not(.batch) .label { display: none; }
}

@container (max-width: 275px) {
  .batch .label { display: none; }
}

.sv-export-btn .sv-caret {
  width: 10px;
  height: 10px;
}

.sv-export-btn select {
  position: absolute;
  inset: 0;
  width: 100%;
  height: 100%;
  opacity: 0;
  cursor: inherit;
}

.sv-export-btn:hover:not(:has(select:disabled)) {
  background: var(--ag-accent-subtle);
}

.sv-export-btn:has(select:focus-visible) {
  outline: 2px solid var(--ag-accent);
  outline-offset: 2px;
}

.sv-export-btn:has(select:disabled) {
  opacity: 0.5;
  cursor: not-allowed;
}
</style>
