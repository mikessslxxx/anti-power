<script setup lang="ts">
defineProps<{ title: string; description?: string; heading?: 'h2' | 'h3' }>();
</script>

<template>
  <div class="um-row">
    <div class="um-row-main">
      <component :is="heading ?? 'h2'" class="um-row-title">{{ title }}<slot name="state" /></component>
      <p v-if="description" class="um-row-desc">{{ description }}</p>
      <slot name="details" />
    </div>
    <slot />
  </div>
</template>

<style>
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

.um-btn {
  height: 30px;
  padding: 0 13px;
  box-shadow: inset 0 0 0 1px var(--ag-border-hover);
  white-space: nowrap;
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
</style>
