import { openUrl, revealItemInDir } from '@tauri-apps/plugin-opener';

export { openUrl };
export const isMac = /mac/i.test(navigator.platform);

export async function reveal(path: string) {
  try {
    await revealItemInDir(path);
  } catch {
    // The path may no longer exist
  }
}
