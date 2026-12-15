import { onBeforeUnmount } from 'vue';
import { useI18n } from 'vue-i18n';
import { ask } from '@tauri-apps/plugin-dialog';

export function useConfirm() {
  const { t } = useI18n();
  let disposed = false;
  onBeforeUnmount(() => { disposed = true; });

  return async (message: string, title: string, okLabel = title) => {
    const confirmed = await ask(message, { title, kind: 'warning', okLabel, cancelLabel: t('sessionViewer.cancel') });
    return confirmed && !disposed;
  };
}
