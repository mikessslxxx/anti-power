<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from "vue";
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { parseNavigation, type SessionSource, type View } from "./navigation";
import { version } from "../package.json";
import TitleBar from "./components/TitleBar.vue";
import SideNav from "./components/SideNav.vue";
import AboutModal from "./components/AboutModal.vue";
import UsageMonitorPage from "./components/UsageMonitorPage.vue";
import TaskLogGuard from "./components/TaskLogGuard.vue";
import SessionViewer from "./components/SessionViewer.vue";
import FlowBackground from "./components/FlowBackground.vue";

const GITHUB_URL = "https://github.com/mikessslxxx/anti-power";
// Use the window width so collapsing the sidebar cannot expand the session controls again
const narrowWindow = window.matchMedia("(max-width: 959px)");
const compact = ref(narrowWindow.matches);
function syncLayout() {
  compact.value = narrowWindow.matches;
}

const view = ref<View>("sessions");
const showAbout = ref(false);
const monitorVersion = ref<string | null | undefined>(undefined);
const viewer = ref<InstanceType<typeof SessionViewer> | null>(null);
const monitor = ref<InstanceType<typeof UsageMonitorPage> | null>(null);
const guard = ref<InstanceType<typeof TaskLogGuard> | null>(null);
const about = ref<InstanceType<typeof AboutModal> | null>(null);
let unlisten: UnlistenFn | undefined;
let disposed = false;

const showLogGuard = computed(() => viewer.value?.versions.showLogGuard ?? false);
watch(showLogGuard, visible => {
  if (!visible && view.value === "guard") view.value = "sessions";
}, { flush: "sync" });

function switchView(next: View | SessionSource) {
  if (next === "guard" && !showLogGuard.value) return;
  if (next === "monitor" || next === "guard") {
    view.value = next;
    viewer.value?.cancelPendingSession();
  } else {
    view.value = "sessions";
    viewer.value?.showSource(next);
  }
}

function findLogSession(id: string) {
  switchView("sessions");
  viewer.value?.openSession({ kind: "session", id, provider: null, profile: null });
}

function navigate(urls: string[]) {
  if (about.value?.installing) return false;
  for (let i = urls.length - 1; i >= 0; i--) {
    const target = parseNavigation(urls[i]);
    if (!target) continue;
    showAbout.value = false;
    switchView(target.kind === "plugins" ? "monitor" : "sessions");
    if (target.kind === "session") viewer.value?.openSession(target);
    return true;
  }
  return false;
}

onMounted(async () => {
  narrowWindow.addEventListener("change", syncLayout);
  let received = false;
  try {
    const stop = await listen<string[]>("deep-link://new-url", ({ payload }) => {
      if (!disposed && navigate(payload)) received = true;
    });
    if (disposed) return stop();
    unlisten = stop;
  } catch (error) {
    if (!disposed) console.error("Failed to listen for deep links", error);
  }
  if (disposed || received) return;
  try {
    const initial = await invoke<string[] | null>("plugin:deep-link|get_current");
    if (!disposed && !received && initial) navigate(initial);
  } catch (error) {
    if (!disposed) console.error("Failed to read the startup deep link", error);
  }
});
onUnmounted(() => {
  narrowWindow.removeEventListener("change", syncLayout);
  disposed = true;
  unlisten?.();
});
</script>

<template>
  <div class="app-wrapper" :class="{ 'about-open': showAbout }">
    <FlowBackground />
    <TitleBar :title="$t('app.title')" />

    <div class="app-body" :class="{ compact }">
      <SideNav
        :model-value="view === 'sessions' ? viewer?.externalSource ?? view : view"
        @update:model-value="switchView"
        :session-count="viewer?.sessionCount"
        :sources="viewer?.externalSources ?? []"
        :deletion-pending="viewer?.deletionPending"
        :monitor-version="monitorVersion"
        :show-log-guard="showLogGuard"
        :guard-status="guard?.status"
        :update-ready="about?.ready"
        @open-about="showAbout = true"
      />
      <main class="app-container">
        <SessionViewer
          v-show="view === 'sessions'"
          ref="viewer"
          :active="view === 'sessions'"
        />
        <UsageMonitorPage
          ref="monitor"
          v-show="view === 'monitor'"
          :active="view === 'monitor'"
          @installed="monitorVersion = $event"
        />
        <TaskLogGuard
          v-if="showLogGuard"
          ref="guard"
          v-show="view === 'guard'"
          :active="view === 'guard'"
          @find="findLogSession"
        />
      </main>
    </div>

    <AboutModal
      ref="about"
      :open="showAbout"
      :busy="viewer?.actionsBusy || monitor?.changing || guard?.busy"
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

.about-open > .titlebar,
.about-open > .app-body {
  filter: blur(4px);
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
