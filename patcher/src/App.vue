<script setup lang="ts">
import { onMounted, onUnmounted, ref } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { parseNavigation, type View } from "./navigation";
import { version } from "../package.json";
import TitleBar from "./components/TitleBar.vue";
import SideNav from "./components/SideNav.vue";
import AboutModal from "./components/AboutModal.vue";
import UsageMonitorPage from "./components/UsageMonitorPage.vue";
import SessionViewer from "./components/SessionViewer.vue";
import FlowBackground from "./components/FlowBackground.vue";

const GITHUB_URL = "https://github.com/mikessslxxx/anti-power";
const view = ref<View>("sessions");
const showAbout = ref(false);
const sessionCount = ref<number | null>(null);
const monitorVersion = ref<string | null | undefined>(undefined);
const viewer = ref<InstanceType<typeof SessionViewer> | null>(null);
let unlisten: UnlistenFn | undefined;
let disposed = false;

function navigate(urls: string[]) {
  for (const url of urls) {
    const target = parseNavigation(url);
    if (!target) continue;
    showAbout.value = false;
    view.value = target.kind === "plugins" ? "monitor" : "sessions";
    if (target.kind === "session") viewer.value?.openSession(target);
  }
}

onMounted(async () => {
  let received = false;
  unlisten = await listen<string[]>("deep-link://new-url", ({ payload }) => {
    received = true;
    navigate(payload);
  });
  if (disposed) return unlisten();
  const initial = await invoke<string[] | null>("plugin:deep-link|get_current");
  if (!disposed && !received && initial) navigate(initial);
});
onUnmounted(() => {
  disposed = true;
  unlisten?.();
});
</script>

<template>
  <div class="app-wrapper">
    <FlowBackground />
    <TitleBar :title="$t('app.title')" />

    <div class="app-body">
      <SideNav
        v-model="view"
        :session-count="sessionCount"
        :monitor-version="monitorVersion"
        @open-about="showAbout = true"
      />
      <main class="app-container">
        <SessionViewer
          v-show="view === 'sessions'"
          ref="viewer"
          :active="view === 'sessions'"
          @count="sessionCount = $event"
        />
        <UsageMonitorPage
          v-show="view === 'monitor'"
          :active="view === 'monitor'"
          @installed="monitorVersion = $event"
        />
      </main>
    </div>

    <AboutModal
      :show="showAbout"
      :version="version"
      :githubUrl="GITHUB_URL"
      @close="showAbout = false"
    />
  </div>
</template>

<style scoped>
.app-wrapper {
  position: relative;
  height: 100vh;
  min-width: 0;
  display: flex;
  flex-direction: column;
  background-color: var(--ag-bg);
  color: var(--ag-text);
  overflow: hidden;
}

.app-body {
  position: relative;
  z-index: 1;
  flex: 1;
  min-height: 0;
  display: flex;
}

.app-container {
  flex: 1;
  min-width: 0;
  min-height: 0;
  display: grid;
  grid-template-rows: minmax(0, 1fr);
  padding: 16px 20px 18px 18px;
}

.app-container > * {
  grid-area: 1 / 1;
}
</style>
