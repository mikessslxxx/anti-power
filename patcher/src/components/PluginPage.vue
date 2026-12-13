<script setup lang="ts">
import { useId } from 'vue';

defineProps<{ title: string; busy: boolean; loading: boolean }>();
defineEmits<{ refresh: [] }>();
const titleId = useId();
</script>

<template>
  <section class="um-page" :aria-labelledby="titleId">
    <header class="um-header">
      <h1 :id="titleId" class="um-title">{{ title }}</h1>
      <button class="um-btn" :disabled="busy" @click="$emit('refresh')">
        <svg :class="{ spinning: loading }" viewBox="0 0 16 16" aria-hidden="true"><path d="M13.25 8A5.25 5.25 0 1 1 11.7 4.3" /><path d="M13.25 2.5v2.75H10.5" /></svg>
        <span>{{ $t('sessionViewer.refresh') }}</span>
      </button>
    </header>

    <slot />
  </section>
</template>

<style>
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
  display: flex;
  align-items: baseline;
  gap: 8px;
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

.um-row-desc {
  overflow-wrap: anywhere;
  font-size: 12px;
  line-height: 1.55;
  color: var(--ag-text-secondary);
}

.um-path {
  font-family: var(--ag-font-mono);
  font-size: 11.5px;
  user-select: text;
}

.um-state {
  font-size: 11.5px;
  font-weight: 500;
  color: var(--ag-text-tertiary);
}

.um-state-ok { color: var(--ag-success); }
.um-state-warn { color: var(--ag-warning); }
.um-state-error { color: var(--ag-error); }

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

.um-page .spinning {
  animation: spin 0.9s linear infinite;
}
</style>
