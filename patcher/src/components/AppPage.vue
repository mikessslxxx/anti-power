<script setup lang="ts">
import { useId } from 'vue';

defineProps<{ title: string; busy: boolean; loading: boolean }>();
defineEmits<{ refresh: [] }>();
const titleId = useId();
</script>

<template>
  <section class="app-page" :aria-labelledby="titleId">
    <header>
      <h1 :id="titleId">{{ title }}</h1>
      <div class="page-tools">
        <slot name="tools" />
        <button class="page-btn" :disabled="busy" @click="$emit('refresh')">
          <svg :class="{ spinning: loading }" viewBox="0 0 16 16" aria-hidden="true"><path d="M13.25 8A5.25 5.25 0 1 1 11.7 4.3" /><path d="M13.25 2.5v2.75H10.5" /></svg>
          <span>{{ $t('sessionViewer.refresh') }}</span>
        </button>
      </div>
    </header>

    <slot />
  </section>
</template>

<style scoped>
.app-page {
  display: flex;
  flex-direction: column;
  gap: var(--page-gap, 12px);
  min-height: 0;
  min-width: 0;
}

header {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px 12px;
  flex-shrink: 0;
}

h1 {
  font-size: 17px;
  line-height: 32px;
  font-weight: 650;
  letter-spacing: -0.01em;
  color: var(--ag-text-strong);
}

.page-tools {
  display: flex;
  align-items: center;
  justify-content: flex-end;
  min-width: 0;
  margin-inline-start: auto;
  gap: 8px;
}

.page-tools > button { flex-shrink: 0; }
.page-tools > button:disabled { opacity: var(--refresh-disabled, 0.45); cursor: not-allowed; }

@media (max-width: 620px) {
  .page-tools { flex-wrap: wrap; }
}
</style>
