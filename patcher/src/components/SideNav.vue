<script setup lang="ts">
import type { ExternalApp, SessionSource, View } from '../navigation';
import type { GuardStatus } from './TaskLogGuard.vue';

defineProps<{
  sessionCount?: number;
  sources: { id: ExternalApp; count: number }[];
  deletionPending?: boolean;
  updateReady?: boolean;
  // undefined while the status is unknown, null when not installed
  monitorVersion: string | null | undefined;
  guardStatus: GuardStatus | undefined;
}>();
defineEmits<{ openAbout: [] }>();
const view = defineModel<View | SessionSource>({ required: true });
</script>

<template>
  <nav class="side-nav" :aria-label="$t('nav.label')">
    <ul class="nav-list">
      <li>
        <button
          class="nav-item"
          :class="{ active: view === 'sessions' }"
          :aria-current="view === 'sessions' ? 'page' : undefined"
          :title="$t('nav.sessions')"
          :disabled="deletionPending && view !== 'sessions'"
          @click="view = 'sessions'"
        >
          <svg viewBox="0 0 20 20" aria-hidden="true">
            <path d="M3.5 5.25A1.75 1.75 0 0 1 5.25 3.5h9.5a1.75 1.75 0 0 1 1.75 1.75v6.5a1.75 1.75 0 0 1-1.75 1.75H10l-3.75 3v-3h-1a1.75 1.75 0 0 1-1.75-1.75z" />
            <path d="M7 7.5h6M7 10h3.5" />
          </svg>
          <span class="nav-label">{{ $t('nav.sessions') }}</span>
          <span v-if="sessionCount !== undefined" class="nav-badge" :title="$t('nav.sessionTotalHint')">{{ sessionCount }}</span>
        </button>
        <ul v-if="sources.length" class="nav-sources">
          <li v-for="{ id, count } in sources" :key="id">
            <button
              class="nav-item"
              :class="{ active: view === id }"
              :aria-current="view === id ? 'page' : undefined"
              :title="`${$t('sessionViewer.providers.' + id)} · ${$t('sessionViewer.sessionCount', { count })}`"
              :disabled="deletionPending"
              @click="view = id"
            >
              <svg v-if="id === 't3code'" viewBox="0 0 20 20" aria-hidden="true">
                <rect x="2.5" y="3.5" width="15" height="13" rx="3" />
                <path d="m6 7 3 3-3 3m5 0h3" />
              </svg>
              <svg v-else viewBox="0 0 20 20" aria-hidden="true">
                <path d="m5 15 .7-5.1L12 3.6a3.2 3.2 0 0 1 4.5 4.5l-2.9 2.8H10l1.9 1.8-1.8 1.7L5 15Zm-2.5 2.5L10 10" />
              </svg>
              <span class="nav-label">{{ $t('sessionViewer.providers.' + id) }}</span>
              <span class="nav-badge" :title="$t('nav.sessionTotalHint')">{{ count }}</span>
            </button>
          </li>
        </ul>
      </li>
      <li>
        <button
          class="nav-item"
          :class="{ active: view === 'monitor' }"
          :aria-current="view === 'monitor' ? 'page' : undefined"
          :title="$t('nav.monitor')"
          @click="view = 'monitor'"
        >
          <svg viewBox="0 0 20 20" aria-hidden="true">
            <path d="M3.25 14.5a7 7 0 1 1 13.5 0" />
            <path d="m10 11.75 3-4" />
            <circle cx="10" cy="11.75" r="1.1" />
          </svg>
          <span class="nav-label">{{ $t('nav.monitor') }}</span>
          <span
            v-if="monitorVersion !== undefined"
            class="nav-dot"
            :class="{ on: monitorVersion }"
            :title="monitorVersion ? `v${monitorVersion}` : $t('pluginModal.notInstalled')"
          ></span>
        </button>
      </li>
      <li>
        <button
          class="nav-item"
          :class="{ active: view === 'guard' }"
          :aria-current="view === 'guard' ? 'page' : undefined"
          :title="$t('logGuard.title')"
          @click="view = 'guard'"
        >
          <svg viewBox="0 0 20 20" aria-hidden="true">
            <path d="M10 2.5 17 5.4V9c0 4.2-2.7 7-7 8.7C5.7 16 3 13.2 3 9V5.4z" />
            <path d="M6 10h2l1.8-3 1.6 5 1.4-2H14" />
          </svg>
          <span class="nav-label">{{ $t('logGuard.title') }}</span>
          <span
            v-if="guardStatus"
            class="nav-dot"
            :class="{ on: guardStatus === 'gentle' || guardStatus === 'strict', warning: guardStatus === 'conflict' || guardStatus === 'legacy' }"
            :title="$t('logGuard.' + guardStatus)"
          ></span>
        </button>
      </li>
    </ul>

    <div class="nav-footer">
      <button class="nav-item" :title="$t(updateReady ? 'aboutModal.ready' : 'titleBar.about')" @click="$emit('openAbout')">
        <svg viewBox="0 0 20 20" aria-hidden="true">
          <circle cx="10" cy="10" r="6.75" />
          <path d="M10 13.25V9.5M10 6.75h.01" />
        </svg>
        <span class="nav-label">{{ $t('titleBar.about') }}</span>
        <span v-if="updateReady" class="nav-update">{{ $t('aboutModal.ready') }}</span>
      </button>
    </div>
  </nav>
</template>

<style scoped>
.side-nav {
  display: flex;
  flex-direction: column;
  justify-content: space-between;
  width: 188px;
  flex-shrink: 0;
  padding: 14px 10px;
  background: var(--ag-glass);
  border-right: 1px solid var(--ag-titlebar-border);
  backdrop-filter: blur(16px) saturate(160%);
  -webkit-backdrop-filter: blur(16px) saturate(160%);
}

.nav-list {
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.nav-item {
  position: relative;
  display: flex;
  align-items: center;
  gap: 10px;
  width: 100%;
  height: 36px;
  padding: 0 10px;
  border-radius: var(--radius-md);
  font-size: 13px;
  font-weight: 500;
  color: var(--ag-text-secondary);
  text-align: left;
  cursor: pointer;
  transition: background var(--transition-fast), color var(--transition-fast);
}

.nav-item svg {
  width: 18px;
  height: 18px;
  flex-shrink: 0;
  fill: none;
  stroke: currentColor;
  stroke-width: 1.5;
  stroke-linecap: round;
  stroke-linejoin: round;
}

.nav-item:hover:not(:disabled) {
  background: var(--ag-hover);
  color: var(--ag-text-strong);
}

.nav-item:disabled {
  opacity: 0.5;
  cursor: not-allowed;
}

.nav-sources {
  margin: 3px 0 7px 19px;
  padding-left: 7px;
  border-left: 1px solid var(--ag-border-hover);
}

.nav-sources .nav-item {
  height: 32px;
  gap: 7px;
  padding-left: 8px;
  font-size: 12.5px;
}

.nav-sources svg {
  width: 16px;
  height: 16px;
}

.nav-item.active {
  background: var(--ag-accent-subtle);
  color: var(--ag-text-strong);
  font-weight: 600;
}

.nav-item.active svg {
  color: var(--ag-accent);
}

.nav-label {
  flex: 1;
  min-width: 0;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.nav-badge {
  min-width: 22px;
  padding: 0 6px;
  border-radius: var(--radius-pill);
  background: var(--ag-surface-3);
  font-size: 10.5px;
  font-weight: 600;
  line-height: 18px;
  text-align: center;
  color: var(--ag-text-secondary);
}

.nav-item.active .nav-badge {
  background: var(--ag-accent-solid);
  color: #fff;
}

.nav-dot {
  width: 7px;
  height: 7px;
  margin-right: 4px;
  border-radius: 50%;
  background: var(--ag-text-muted);
  opacity: 0.6;
}

.nav-dot.on {
  background: var(--ag-success);
  opacity: 1;
}

.nav-dot.warning {
  background: var(--ag-warning);
  opacity: 1;
}

.nav-footer {
  padding-top: 10px;
  border-top: 1px solid var(--ag-border);
}

.nav-update {
  padding: 1px 7px;
  border-radius: var(--radius-pill);
  font-size: 11px;
  background: var(--ag-success-subtle);
  color: var(--ag-success);
}

/* Collapse to an icon rail on narrow windows */
@media (max-width: 880px) {
  .nav-update {
    position: absolute;
    top: 7px;
    right: 8px;
    width: 7px;
    height: 7px;
    padding: 0;
    overflow: hidden;
    background: var(--ag-success);
  }

  .side-nav {
    width: 58px;
    padding-inline: 5px;
  }

  .nav-sources {
    margin: 2px 0 6px;
    padding: 0 0 6px;
    border-left: none;
    border-bottom: 1px solid var(--ag-border);
  }

  .nav-item,
  .nav-sources .nav-item {
    justify-content: center;
    padding: 0;
  }

  .nav-item:has(.nav-badge) {
    flex-direction: column;
    height: 46px;
    gap: 2px;
  }

  .nav-list > li > button .nav-label,
  .nav-footer .nav-label,
  .nav-sources .nav-badge {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
  }

  .nav-sources .nav-label {
    flex: none;
    font-size: 10px;
  }

  .nav-badge {
    min-width: 0;
    padding: 0 4px;
    font-size: 9px;
    line-height: 14px;
  }

  .nav-dot {
    position: absolute;
    top: 7px;
    right: 8px;
    margin: 0;
  }
}
</style>
