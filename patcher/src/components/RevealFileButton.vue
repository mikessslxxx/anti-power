<script setup lang="ts">
import { reveal } from '../platform';

defineProps<{ path: string; compact?: boolean }>();
</script>

<template>
  <button
    :class="{ compact }"
    :title="$t('sessionViewer.revealFile')"
    :aria-label="$t('sessionViewer.revealFile')"
    @click="reveal(path)"
  >
    <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M9.5 2.75h3.75V6.5M13.25 2.75 8 8M11.75 9.5v2.75c0 .55-.45 1-1 1h-7c-.55 0-1-.45-1-1v-7c0-.55.45-1 1-1H6.5" /></svg>
  </button>
</template>

<style scoped>
button {
  display: grid;
  place-items: center;
  width: 28px;
  height: 28px;
  border-radius: var(--radius-sm);
  color: var(--ag-text-tertiary);
  cursor: pointer;
}

button.compact {
  flex-shrink: 0;
  width: 22px;
  height: 22px;
  border-radius: 6px;
  color: var(--ag-text-muted);
}

svg { width: 14px; height: 14px; }
button.compact svg { width: 13px; height: 13px; }

button:hover {
  background: var(--ag-hover);
  color: var(--ag-text-strong);
}
</style>
