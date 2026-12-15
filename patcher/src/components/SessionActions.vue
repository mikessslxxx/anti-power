<script setup lang="ts">
import { computed } from 'vue';
import { useI18n } from 'vue-i18n';

export interface ExportDirectory { path: string; custom: boolean }
export type ExportAction = 'md' | 'zip' | 'folder' | 'downloads';

const props = defineProps<{
  batch?: boolean;
  disabled: boolean;
  noMessages?: boolean;
  canExport: boolean;
  canDelete: boolean;
  deleting: boolean;
  directory: ExportDirectory | null;
  exporting?: boolean;
}>();

const emit = defineEmits<{ choose: [format: ExportAction]; delete: [] }>();
const { t } = useI18n();
const deleteLabel = computed(() => t(props.batch ? 'sessionViewer.batchDelete' : 'sessionViewer.deleteSession'));
const label = computed(() => {
  if (props.exporting) return t('sessionViewer.exporting');
  return t(props.batch ? 'sessionViewer.batchExport' : 'sessionViewer.exportSession');
});

function choose(event: Event) {
  const select = event.currentTarget as HTMLSelectElement;
  const format = select.value;
  select.value = '';
  if (format === 'md' || format === 'zip' || format === 'folder' || format === 'downloads') emit('choose', format);
}
</script>

<template>
  <span v-if="batch || canExport" class="sv-export-btn" :title="canExport ? label : $t('sessionViewer.exportIndexOnly')">
    <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M8 2v7.5m-3-3 3 3 3-3M2.5 10v3.5h11V10" /></svg>
    <span class="layout-detail" aria-hidden="true">
      {{ batch ? $t('sessionViewer.exportShort') : label }}
    </span>
    <svg class="sv-caret" viewBox="0 0 12 12" aria-hidden="true"><path d="m2.5 4.5 3.5 3.5 3.5-3.5" /></svg>
    <select :disabled="disabled" :aria-label="label" @change="choose">
      <option value="" disabled selected>{{ label }}</option>
      <option value="md" :disabled="!canExport || noMessages">{{ $t('sessionViewer.exportMarkdown') }}</option>
      <option value="zip" :disabled="!canExport">{{ $t('sessionViewer.exportArchive') }}</option>
      <optgroup :label="directory ? $t('sessionViewer.exportDestination', { path: directory.path }) : $t('sessionViewer.exportFolder')">
        <option value="folder">{{ $t('sessionViewer.chooseExportFolder') }}</option>
        <option v-if="directory?.custom" value="downloads">{{ $t('sessionViewer.useDownloads') }}</option>
      </optgroup>
    </select>
  </span>
  <button
    v-if="canDelete" class="sv-danger-btn" :class="{ solid: batch }"
    :disabled="disabled" :title="deleteLabel" :aria-label="deleteLabel" @click="$emit('delete')"
  >
    <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M2.75 4.25h10.5M6.25 4.25V2.75h3.5v1.5M4.25 4.25l.6 8.6c.06.8.72 1.4 1.5 1.4h3.3c.78 0 1.44-.6 1.5-1.4l.6-8.6" /></svg>
    <span class="layout-detail">{{ $t(deleting ? 'sessionViewer.deleting' : batch ? 'sessionViewer.deleteShort' : 'sessionViewer.deleteSession') }}</span>
  </button>
</template>

<style scoped>
.sv-export-btn,
.sv-danger-btn {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  height: 28px;
  padding: 0 var(--action-padding, 12px);
  border-radius: var(--radius-pill);
  font-size: 12px;
  font-weight: 500;
  white-space: nowrap;
  cursor: pointer;
  transition: background var(--transition-fast), color var(--transition-fast), padding var(--transition-normal);
}

.sv-danger-btn {
  box-shadow: inset 0 0 0 1px var(--ag-error-border);
  color: var(--ag-error);
}

.sv-danger-btn:hover:not(:disabled) {
  background: var(--ag-error-subtle);
}

.sv-danger-btn.solid {
  background: var(--ag-error-solid);
  box-shadow: none;
  color: #fff;
}

.sv-danger-btn.solid:hover:not(:disabled) {
  background: var(--ag-error-solid);
  filter: brightness(1.1);
}

.sv-export-btn {
  position: relative;
  box-shadow: inset 0 0 0 1px var(--ag-border-hover);
  color: var(--ag-accent);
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
  overflow: hidden;
  text-overflow: ellipsis;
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

.sv-danger-btn:disabled,
.sv-export-btn:has(select:disabled) {
  opacity: 0.5;
  cursor: not-allowed;
}
</style>
