<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from 'vue';

defineProps<{ title: string; locked?: boolean }>();
defineEmits<{ close: [] }>();
const dialog = ref<HTMLDialogElement | null>(null);

onMounted(() => dialog.value?.showModal());
onBeforeUnmount(() => dialog.value?.close());
</script>

<template>
  <dialog ref="dialog" :aria-label="title" @cancel.prevent="!locked && $emit('close')" @click.self="!locked && $emit('close')">
    <div class="modal">
      <button class="close-btn" autofocus :disabled="locked" :aria-label="$t('titleBar.close')" @click="$emit('close')">
        <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
          <path d="m3.5 3.5 9 9m0-9-9 9" stroke="currentColor" stroke-linecap="round" stroke-width="1.6" />
        </svg>
      </button>
      <slot />
    </div>
  </dialog>
</template>

<style scoped>
dialog {
  width: min(344px, calc(100% - 32px));
  max-height: calc(100% - 32px);
  margin: auto;
  padding: 0;
  border: 1px solid var(--ag-border);
  border-radius: var(--radius-xl);
  background: var(--ag-surface);
  color: var(--ag-text);
  box-shadow: var(--ag-shadow-xl);
}

dialog[open] {
  animation: modal-in 0.22s cubic-bezier(0.16, 1, 0.3, 1);
}

dialog::backdrop {
  background: rgba(10, 16, 28, 0.32);
}

dialog[open]::backdrop {
  animation: backdrop-in 0.22s ease-out;
}

@keyframes modal-in {
  from { opacity: 0; transform: translateY(6px) scale(0.985); }
}

@keyframes backdrop-in {
  from { opacity: 0; }
}

.modal {
  position: relative;
  padding: 28px 24px 16px;
}

.close-btn {
  position: absolute;
  top: 10px;
  right: 10px;
  display: grid;
  place-items: center;
  width: 26px;
  height: 26px;
  border-radius: var(--radius-sm);
  color: var(--ag-text-tertiary);
  cursor: pointer;
}

.close-btn:hover:not(:disabled) {
  color: var(--ag-text);
  background: var(--ag-hover);
}

.close-btn:disabled { opacity: 0.4; cursor: not-allowed; }
</style>
