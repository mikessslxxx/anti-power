<template>
  <section class="sv-panel" aria-labelledby="sv-title">
    <header class="sv-header">
      <h1 id="sv-title" class="sv-title">{{ externalSource ? sourceLabel(externalSource) : $t('sessionViewer.title') }}</h1>
      <div class="sv-header-tools">
        <div class="sv-search">
          <svg viewBox="0 0 16 16" aria-hidden="true"><circle cx="7" cy="7" r="4.25" /><path d="m10.25 10.25 3 3" /></svg>
          <input
            ref="searchInput"
            v-model="searchQuery"
            type="search"
            :placeholder="$t('sessionViewer.searchPlaceholder')"
            :aria-label="$t('sessionViewer.searchLabel')"
            :disabled="deletionPending"
            @input="editFilters"
            @keydown.esc="clearSearch"
          />
          <button v-if="searchQuery" class="sv-clear-search" :disabled="deletionPending" :aria-label="$t('sessionViewer.clearSearch')" @click="clearSearch">×</button>
        </div>
        <div ref="menuRoot" class="sv-menu" @keydown.esc="closeMenu(true)">
          <button ref="menuButton" class="sv-btn" :aria-expanded="menuOpen" aria-controls="sv-options-menu" @click="menuOpen = !menuOpen">
            <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M2.75 4.75h6.5M12.25 4.75h1M2.75 11.25h1M6.75 11.25h6.5" /><circle cx="10.75" cy="4.75" r="1.5" /><circle cx="5.25" cy="11.25" r="1.5" /></svg>
            <span>{{ $t('sessionViewer.options') }}</span>
            <span v-if="activeOptionCount" class="sv-btn-count">{{ activeOptionCount }}</span>
          </button>
          <div v-show="menuOpen" id="sv-options-menu" class="sv-menu-panel">
            <label class="sv-menu-item" :title="$t('sessionViewer.hideIndexOnlyHint')">
              <input v-model="hideIndexOnly" type="checkbox" :disabled="deletionPending" @change="editFilters" />
              <span>{{ $t('sessionViewer.hideIndexOnly') }}</span>
            </label>
            <div class="sv-menu-heading">{{ $t('sessionViewer.cleanOptions') }}</div>
            <label class="sv-menu-item" :title="$t('sessionViewer.optionAppCacheHint')">
              <input v-model="cleanOptions.appCache" type="checkbox" :disabled="actionsBusy" />
              <span>{{ $t('sessionViewer.optionAppCache') }}</span>
            </label>
            <label class="sv-menu-item" :title="$t('sessionViewer.optionCcSwitchHint')">
              <input v-model="cleanOptions.ccSwitch" type="checkbox" :disabled="actionsBusy" />
              <span>{{ $t('sessionViewer.optionCcSwitch') }}</span>
            </label>
            <label class="sv-menu-item" :title="$t('sessionViewer.optionUsageMonitorHint')">
              <input v-model="cleanOptions.usageMonitor" type="checkbox" :disabled="actionsBusy" />
              <span>{{ $t('sessionViewer.optionUsageMonitor') }}</span>
            </label>
            <label class="sv-menu-item" :title="$t('sessionViewer.optionCockpitHint')">
              <input v-model="cleanOptions.cockpit" type="checkbox" :disabled="actionsBusy" />
              <span>{{ $t('sessionViewer.optionCockpit') }}</span>
            </label>
            <label v-if="rpcCacheAvailable || cleanOptions.rpcCache" class="sv-menu-item" :title="$t('sessionViewer.optionRpcHint')">
              <input v-model="cleanOptions.rpcCache" type="checkbox" :disabled="actionsBusy" />
              <span>{{ $t('sessionViewer.optionRpc') }}</span>
            </label>
            <template v-if="magpieStoreAvailable">
              <div class="sv-menu-divider"></div>
              <button class="sv-menu-item sv-menu-action" :disabled="actionsBusy" @click="closeMenu(true); cleanMagpieProbes()">
                {{ $t('sessionViewer.cleanMagpieProbes') }}
              </button>
            </template>
          </div>
        </div>
        <button class="sv-btn" :disabled="actionsBusy" @click="refreshSessions">
          <svg :class="{ spinning: isScanning }" viewBox="0 0 16 16" aria-hidden="true"><path d="M13.25 8A5.25 5.25 0 1 1 11.7 4.3" /><path d="M13.25 2.5v2.75H10.5" /></svg>
          <span>{{ $t('sessionViewer.refresh') }}</span>
        </button>
      </div>
    </header>

    <div v-if="!externalSource" class="sv-tabs" role="radiogroup" :aria-label="$t('sessionViewer.filterLabel')">
      <label
        v-for="option in originOptions"
        :key="option.value"
        class="sv-tab"
        :class="{ active: filterOrigin === option.value, disabled: deletionPending }"
        :title="option.title"
      >
        <input v-model="filterOrigin" class="sv-sr-only" type="radio" :value="option.value" :disabled="deletionPending" @change="editFilters" />
        <span>{{ option.label }}</span>
        <span v-if="option.version" class="sv-tab-version">{{ option.version }}</span>
        <span class="sv-tab-count">{{ option.count }}</span>
      </label>
    </div>

    <div ref="feedbackStack" class="sv-feedback-stack" role="region" :aria-label="$t('sessionViewer.feedbackLabel')" tabindex="0">
      <!-- Action results come before standing scan notices -->
      <div v-if="folderError" ref="folderBanner" class="sv-feedback sv-error" role="alert">
        {{ $t('sessionViewer.exportFolderFailed', { error: folderError }) }}
      </div>
      <div
        v-if="batchResult"
        ref="batchBanner"
        class="sv-feedback"
        :class="batchResult.failed ? 'sv-error' : batchResult.issues.length || batchResult.remaining ? 'sv-notice' : 'sv-success'"
      >
        <div class="sv-feedback-row">
          <span role="status">
            {{ $t('sessionViewer.batchExportResult', {
              saved: batchResult.saved, skipped: batchResult.issues.length - batchResult.failed, failed: batchResult.failed,
            }) }}
            <span v-if="batchResult.remaining"> · {{ $t('sessionViewer.batchRemaining', { count: batchResult.remaining }) }}</span>
          </span>
          <button v-if="batchResult.firstPath" class="sv-btn" :title="batchResult.firstPath" @click="reveal(batchResult.firstPath)">
            {{ $t('sessionViewer.revealFile') }}
          </button>
        </div>
        <details v-if="batchResult.issues.length">
          <summary>{{ $t('sessionViewer.batchExportIssues') }}</summary>
          <ul>
            <li v-for="issue in batchResult.issues" :key="issue.sourcePath" :title="issue.sourcePath">
              {{ issue.name }} · {{ issue.reason }}
            </li>
          </ul>
        </details>
      </div>
      <div v-if="confirmationError" ref="confirmBanner" class="sv-feedback sv-error" role="alert">
        {{ $t('sessionViewer.confirmFailed', { error: confirmationError }) }}
      </div>
      <div
        v-if="hubFeedback"
        ref="hubFeedbackBanner"
        class="sv-feedback"
        :class="hubFeedback.error ? 'sv-error' : 'sv-success'"
        :role="hubFeedback.error ? 'alert' : 'status'"
      >
        {{ hubFeedback.text }}
      </div>
      <div
        v-if="magpieFeedback"
        ref="magpieBanner"
        class="sv-feedback"
        :class="magpieFeedback.error ? 'sv-error' : 'sv-notice'"
        :role="magpieFeedback.error ? 'alert' : 'status'"
      >
        {{ magpieFeedback.text }}
      </div>
      <div
        v-if="deleteResult"
        ref="deleteBanner"
        class="sv-feedback"
        :class="deleteResult.failures.length || deleteResult.warnings.length ? 'sv-error' : 'sv-success'"
      >
        <div role="status">
          {{ $t('sessionViewer.deleteResult', { deleted: deleteResult.deleted, failed: deleteResult.failures.length }) }}
          <div v-if="deleteResult.orphanIndexesDeleted">
            {{ $t('sessionViewer.orphanIndexesDeleted', { count: deleteResult.orphanIndexesDeleted }) }}
          </div>
        </div>
        <ul v-if="deleteResult.failures.length">
          <li v-for="failure in deleteResult.failures" :key="failure.key" :title="failure.sourcePath">
            {{ $t('sessionViewer.deleteFailed', { name: failure.name, error: failure.error }) }}
          </li>
        </ul>
        <template v-if="deleteResult.warnings.length">
          <div>{{ $t('sessionViewer.deleteWarnings') }}</div>
          <ul>
            <li v-for="warning in deleteResult.warnings" :key="warning">{{ warning }}</li>
          </ul>
        </template>
      </div>
      <div v-if="scanError" ref="scanErrorBanner" class="sv-feedback sv-error" role="alert">
        {{ $t('sessionViewer.scanFailed', { error: scanError }) }}
      </div>
      <div v-if="scanWarnings.length" ref="recoveryBanner" class="sv-feedback sv-error" role="alert">
        <div>{{ $t('sessionViewer.recoveryPending') }}</div>
        <ul>
          <li v-for="warning in scanWarnings" :key="warning">{{ warning }}</li>
        </ul>
      </div>
      <div v-if="orphanHubs.length" ref="orphanHubsBanner" class="sv-feedback sv-notice">
        <div v-for="hub in orphanHubs" :key="hub.pid" class="sv-feedback-row">
          <span role="status">{{ $t('sessionViewer.orphanHubFound', { pid: hub.pid }) }}</span>
          <button v-if="orphanHubStopSupported" class="sv-btn" :disabled="actionsBusy" @click="stopOrphanHub(hub)">
            {{ $t('sessionViewer.stopOrphanHub') }}
          </button>
        </div>
        <div v-if="!orphanHubStopSupported" class="sv-feedback-row" role="status">
          {{ $t('sessionViewer.orphanHubStopUnavailable') }}
        </div>
      </div>
      <div v-if="ccSwitchVerificationPending" ref="ccSwitchBanner" class="sv-feedback sv-notice" role="status">
        {{ $t('sessionViewer.ccSwitchVerificationPending') }}
      </div>
      <div v-if="cockpitCleanupPending" class="sv-feedback sv-notice" role="status">
        {{ $t('sessionViewer.cockpitCleanupPending') }}
      </div>
      <div v-if="usageMonitorCleanupPending" ref="usageMonitorBanner" class="sv-feedback sv-notice" role="status">
        {{ isMac ? $t('sessionViewer.usageMonitorCleanupPendingMac') : $t('sessionViewer.usageMonitorCleanupPending') }}
      </div>
    </div>

    <div class="sv-body">
      <div class="sv-card sv-list-pane" :aria-busy="isScanning">
        <div class="sv-list-meta">
          <span class="sv-count">{{ $t('sessionViewer.sessionCount', { count: filteredSessions.length }) }}</span>
          <label v-if="filteredSessions.length" class="sv-select-all">
            <input type="checkbox" :checked="isAllChecked" :disabled="actionsBusy" @change="toggleAllChecked" />
            <span>{{ $t('sessionViewer.selectAll') }}</span>
          </label>
        </div>
        <div v-if="isScanning" class="sv-empty" role="status">
          <span class="sv-spinner" aria-hidden="true"></span>
          {{ $t('sessionViewer.scanning') }}
        </div>
        <div v-else-if="!filteredSessions.length" class="sv-empty">
          <template v-if="externalSource && !scanError && !sessions.some(row => row.providerId === externalSource)">
            {{ $t('sessionViewer.emptySource', { name: sourceLabel(externalSource) }) }}
          </template>
          <template v-else-if="!scanError || sessions.length">
            {{ $t(sessions.length ? 'sessionViewer.noMatches' : 'sessionViewer.noSessions') }}
          </template>
        </div>
        <div v-else class="sv-list">
          <section v-for="group in groupedSessions" :key="group.key" class="sv-group" :aria-labelledby="'sv-group-' + group.key">
            <h3 :id="'sv-group-' + group.key" class="sv-group-label">
              {{ $t('sessionViewer.groups.' + group.key) }}
              <span class="sv-group-count">{{ group.items.length }}</span>
            </h3>
            <ul>
              <li v-for="family in group.items" :key="sessionKey(family.root)" class="sv-family">
                <div class="sv-item" :class="rowClass(family.root)">
                  <input
                    type="checkbox"
                    class="sv-item-checkbox"
                    :aria-label="$t('sessionViewer.selectSession', { name: sessionName(family.root) })"
                    :checked="checkedSessions.has(sessionKey(family.root))"
                    :disabled="actionsBusy || !matchedSessions.has(family.root)"
                    @change="toggleCheck(sessionKey(family.root))"
                  />
                  <button
                    class="sv-item-open"
                    :aria-current="selectedKey === sessionKey(family.root) ? 'true' : undefined"
                    :title="family.root.sourcePath"
                    :disabled="deletionPending"
                    @click="openSessionRow(family.root)"
                  >
                    <span class="sv-item-head">
                      <span class="sv-item-title" :title="sessionName(family.root)">{{ sessionName(family.root) }}</span>
                      <span v-if="familyRowTime(family)" class="sv-item-time">{{ formatRelativeTime(familyRowTime(family)) }}</span>
                    </span>
                    <span v-if="family.root.summary && family.root.summary !== family.root.title" class="sv-item-summary">{{ family.root.summary }}</span>
                    <span class="sv-item-sub">
                      <span
                        :class="['sv-provider-badge', 'sv-provider-' + family.root.origin]"
                        :title="$t('sessionViewer.providers.' + family.root.origin)"
                      >
                        {{ $t('sessionViewer.providersShort.' + family.root.origin) }}
                      </span>
                      <span v-if="family.root.indexOnly" class="sv-index-only">{{ indexLabel(family.root) }}</span>
                      <span v-if="family.root.forkParentId" class="sv-agent-tag sv-tone-3" :title="$t('sessionViewer.forkHint')">
                        {{ $t('sessionViewer.fork') }}
                      </span>
                      <span v-if="family.root.subagent" :class="agentTagClass(family.root.subagent)" :title="agentTitle(family.root.subagent)">
                        {{ agentLabel(family.root.subagent) }}
                      </span>
                      <span v-if="family.root.projectDir" class="sv-item-project">
                        <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M1.75 4.25c0-.83.67-1.5 1.5-1.5h3l1.5 1.75h5c.83 0 1.5.67 1.5 1.5v5.75c0 .83-.67 1.5-1.5 1.5h-9.5c-.83 0-1.5-.67-1.5-1.5z" /></svg>
                        {{ pathBasename(family.root.projectDir) }}
                      </span>
                    </span>
                  </button>
                </div>
                <template v-if="family.members.length">
                  <button
                    class="sv-family-toggle"
                    :class="{ open: isExpanded(family) }"
                    :aria-expanded="isExpanded(family)"
                    :disabled="deletionPending"
                    @click="toggleFamily(family)"
                  >
                    <svg class="sv-family-caret" viewBox="0 0 12 12" aria-hidden="true"><path d="m4.5 2.5 3.5 3.5-3.5 3.5" /></svg>
                    <span class="sv-family-count">{{ $t('sessionViewer.subagentCount', { count: family.members.length }) }}</span>
                    <span v-if="!isExpanded(family)" class="sv-family-names">
                      <span v-for="name in familyNames(family)" :key="name" class="sv-family-name">
                        <span :class="['sv-agent-dot', 'sv-tone-' + agentTone(name)]"></span>{{ name }}
                      </span>
                    </span>
                    <span v-if="!isExpanded(family) && checkedMembers(family)" class="sv-family-checked">
                      {{ $t('sessionViewer.selectedCount', { count: checkedMembers(family) }) }}
                    </span>
                  </button>
                  <ul v-if="isExpanded(family)" class="sv-children">
                    <li
                      v-for="member in family.members"
                      :key="sessionKey(member.row)"
                      class="sv-item sv-child"
                      :class="rowClass(member.row)"
                      :style="{ '--depth': member.depth - 1 }"
                    >
                      <input
                        type="checkbox"
                        class="sv-item-checkbox"
                        :aria-label="$t('sessionViewer.selectSession', { name: sessionName(member.row) })"
                        :checked="checkedSessions.has(sessionKey(member.row))"
                        :disabled="actionsBusy || !matchedSessions.has(member.row)"
                        @change="toggleCheck(sessionKey(member.row))"
                      />
                      <button
                        class="sv-item-open"
                        :aria-current="selectedKey === sessionKey(member.row) ? 'true' : undefined"
                        :title="sessionName(member.row)"
                        :disabled="deletionPending"
                        @click="openSessionRow(member.row)"
                      >
                        <span class="sv-item-head">
                          <span v-if="member.row.subagent" :class="agentTagClass(member.row.subagent)" :title="agentTitle(member.row.subagent)">
                            {{ member.row.subagent.name || $t('sessionViewer.subagent') }}
                          </span>
                          <span class="sv-item-title sv-child-title">{{ sessionName(member.row) }}</span>
                          <span v-if="member.row.lastActiveAt" class="sv-item-time">{{ formatRelativeTime(member.row.lastActiveAt) }}</span>
                        </span>
                        <span v-if="member.row.indexOnly || member.row.origin !== family.root.origin" class="sv-item-sub">
                          <span
                            v-if="member.row.origin !== family.root.origin"
                            :class="['sv-provider-badge', 'sv-provider-' + member.row.origin]"
                          >
                            {{ $t('sessionViewer.providersShort.' + member.row.origin) }}
                          </span>
                          <span v-if="member.row.indexOnly" class="sv-index-only">{{ indexLabel(member.row) }}</span>
                        </span>
                      </button>
                    </li>
                  </ul>
                </template>
              </li>
            </ul>
          </section>
        </div>
        <Transition name="sv-slide">
          <div v-if="checkedCount || batchProgress" class="sv-batch-bar">
            <template v-if="batchProgress">
              <span class="sv-batch-count" role="status">
                {{ $t('sessionViewer.exporting') }} {{ batchProgress.current }}/{{ batchProgress.total }}
              </span>
              <button
                v-if="batchProgress.current < batchProgress.total"
                class="sv-btn"
                :disabled="batchProgress.canceled"
                @click="batchProgress.canceled = true"
              >
                {{ $t('sessionViewer.cancel') }}
              </button>
            </template>
            <template v-else>
              <span class="sv-batch-count">{{ $t('sessionViewer.selectedCount', { count: checkedCount }) }}</span>
              <SessionExportMenu
                batch
                :disabled="actionsBusy"
                :directory="exportDirectory"
                :index-only="!canBatchExport"
                @choose="batchExport"
              />
              <button v-if="deletableRows.length" class="sv-danger-btn solid" :disabled="actionsBusy" :aria-label="$t('sessionViewer.batchDelete')" @click="batchDelete">
                {{ $t(isDeleting ? 'sessionViewer.deleting' : 'sessionViewer.deleteShort') }}
              </button>
            </template>
          </div>
        </Transition>
      </div>

      <div class="sv-card sv-msg-pane" :aria-busy="isLoadingMessages">
        <div v-if="!selectedSession" class="sv-empty-msg">
          <svg class="sv-empty-icon" viewBox="0 0 64 56" aria-hidden="true">
            <path d="M23 15V11a5 5 0 0 1 5-5h24a5 5 0 0 1 5 5v15a5 5 0 0 1-5 5v7l-8-7h-2" />
            <path d="M7 21a5 5 0 0 1 5-5h25a5 5 0 0 1 5 5v17a5 5 0 0 1-5 5H22l-9 7v-7h-1a5 5 0 0 1-5-5Z" />
            <path d="M16 26h17m-17 7h10" />
          </svg>
          {{ $t('sessionViewer.selectToView') }}
        </div>
        <template v-else>
          <div class="sv-msg-header">
            <nav
              v-if="selectedSession.subagent || selectedSession.forkParentId"
              class="sv-crumbs"
              :aria-label="$t(selectedSession.forkParentId ? 'sessionViewer.fork' : 'sessionViewer.subagent')"
            >
              <template v-if="sessionOwner">
                <button
                  v-if="sessionOwner.session"
                  class="sv-crumb"
                  :class="{ 'sv-fork-source': selectedSession.forkParentId }"
                  :disabled="deletionPending"
                  :title="sessionName(sessionOwner.session) + ' · ' + sessionOwner.id"
                  @click="openSessionRow(sessionOwner.session)"
                >
                  <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M6.5 3.5 2.75 7.25 6.5 11M3 7.25h6.5a3.75 3.75 0 0 1 3.75 3.75v1.5" /></svg>
                  <span class="sv-crumb-label">{{ sessionOwner.label }}</span>
                  <span class="sv-crumb-name">{{ sessionName(sessionOwner.session) }}</span>
                </button>
                <span v-else class="sv-crumb static" :title="sessionOwner.id">
                  <span class="sv-crumb-label">{{ sessionOwner.label }}</span>
                  <span class="sv-crumb-name mono">{{ sessionOwner.id }}</span>
                </span>
                <svg class="sv-crumb-sep" viewBox="0 0 12 12" aria-hidden="true"><path d="m4.5 2.5 3.5 3.5-3.5 3.5" /></svg>
              </template>
              <template v-if="selectedSession.subagent">
                <span :class="agentTagClass(selectedSession.subagent)" :title="agentTitle(selectedSession.subagent)">
                  {{ agentLabel(selectedSession.subagent) }}
                </span>
                <span class="sv-crumb-hint">{{ agentTitle(selectedSession.subagent) }}</span>
              </template>
              <span v-else class="sv-agent-tag sv-tone-3" :title="$t('sessionViewer.forkHint')">{{ $t('sessionViewer.fork') }}</span>
            </nav>
            <div class="sv-msg-title-row">
              <h2 class="sv-msg-session-title">{{ sessionName(selectedSession) }}</h2>
              <div class="sv-session-actions">
                <SessionExportMenu
                  v-if="!selectedSession.indexOnly"
                  :disabled="actionsBusy"
                  :no-messages="!messages.length"
                  :directory="exportDirectory"
                  :exporting="isExporting && exportKey === selectedKey"
                  @choose="exportSession"
                />
                <button
                  v-if="canDelete(selectedSession)"
                  class="sv-danger-btn"
                  :title="$t('sessionViewer.deleteSession')"
                  :disabled="actionsBusy"
                  @click="deleteSelectedSession"
                >
                  <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M2.75 4.25h10.5M6.25 4.25V2.75h3.5v1.5M4.25 4.25l.6 8.6c.06.8.72 1.4 1.5 1.4h3.3c.78 0 1.44-.6 1.5-1.4l.6-8.6" /></svg>
                  <span class="sv-btn-label">{{ $t(isDeleting ? 'sessionViewer.deleting' : 'sessionViewer.deleteSession') }}</span>
                </button>
              </div>
            </div>
            <div v-if="exportKey === selectedKey && exportPath" class="sv-export-result" role="status">
              {{ $t('sessionViewer.exportSaved', { path: exportPath }) }}
            </div>
            <div v-if="exportKey === selectedKey && exportError" class="sv-error-text" role="alert">
              {{ exportError }}
            </div>
            <div class="sv-msg-meta">
              <span
                :class="['sv-provider-badge', 'sv-provider-' + selectedSession.origin]"
                :title="$t('sessionViewer.providers.' + selectedSession.origin)"
              >
                {{ $t('sessionViewer.providersShort.' + selectedSession.origin) }}
              </span>
              <span v-if="!canDelete(selectedSession)" class="sv-index-only">{{ $t('sessionViewer.readOnly') }}</span>
              <span v-if="selectedSession.indexOnly" class="sv-index-only">{{ indexLabel(selectedSession) }}</span>
              <button
                v-if="selectedSession.projectDir"
                class="sv-path-chip"
                :title="selectedSession.projectDir"
                @click="reveal(selectedSession.projectDir)"
              >
                <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M1.75 4.25c0-.83.67-1.5 1.5-1.5h3l1.5 1.75h5c.83 0 1.5.67 1.5 1.5v5.75c0 .83-.67 1.5-1.5 1.5h-9.5c-.83 0-1.5-.67-1.5-1.5z" /></svg>
                <span class="sv-sr-only">{{ $t('sessionViewer.projectDir') }}:</span>
                {{ pathBasename(selectedSession.projectDir) }}
              </button>
              <span v-if="selectedSession.lastActiveAt" class="sv-meta-item">
                {{ new Date(selectedSession.lastActiveAt).toLocaleString() }}
              </span>
              <span v-if="messages.length" class="sv-meta-item">
                {{ $t('sessionViewer.messageCount', { count: messages.length }) }}
              </span>
            </div>
            <div v-if="sessionForks.length" class="sv-agent-strip">
              <span class="sv-agent-strip-label">{{ $t('sessionViewer.forkCount', { count: sessionForks.length }) }}</span>
              <button
                v-for="fork in sessionForks"
                :key="sessionKey(fork)"
                class="sv-agent-chip"
                :disabled="deletionPending"
                :title="sessionName(fork) + ' · ' + fork.sessionId"
                @click="openSessionRow(fork)"
              >
                <span class="sv-agent-dot sv-tone-3"></span>
                <span class="sv-agent-chip-name">{{ sessionName(fork) }}</span>
                <span v-if="fork.lastActiveAt" class="sv-agent-chip-time">{{ formatRelativeTime(fork.lastActiveAt) }}</span>
              </button>
            </div>
            <div v-if="agentChildren.length" class="sv-agent-strip">
              <span class="sv-agent-strip-label">{{ $t('sessionViewer.subagentCount', { count: agentChildren.length }) }}</span>
              <button
                v-for="child in agentChildren"
                :key="sessionKey(child)"
                class="sv-agent-chip"
                :disabled="deletionPending"
                :title="sessionName(child)"
                @click="openSessionRow(child)"
              >
                <span :class="['sv-agent-dot', 'sv-tone-' + agentTone(child.subagent?.name ?? null)]"></span>
                <span class="sv-agent-chip-name">{{ child.subagent?.name || $t('sessionViewer.subagent') }}</span>
                <span v-if="child.lastActiveAt" class="sv-agent-chip-time">{{ formatRelativeTime(child.lastActiveAt) }}</span>
              </button>
            </div>
            <div class="sv-msg-ids">
              <span class="sv-session-id">{{ $t('sessionViewer.sessionId', { id: selectedSession.sessionId }) }}</span>
              <span class="sv-source-path" :title="selectedSession.sourcePath">
                {{ $t('sessionViewer.sourcePath', { path: selectedSession.sourcePath }) }}
              </span>
              <button
                v-if="!selectedSession.indexOnly"
                class="sv-icon-btn"
                :title="$t('sessionViewer.revealFile')"
                :aria-label="$t('sessionViewer.revealFile')"
                @click="reveal(selectedSession.sourcePath)"
              >
                <svg viewBox="0 0 16 16" aria-hidden="true"><path d="M9.5 2.75h3.75V6.5M13.25 2.75 8 8M11.75 9.5v2.75c0 .55-.45 1-1 1h-7c-.55 0-1-.45-1-1v-7c0-.55.45-1 1-1H6.5" /></svg>
              </button>
            </div>
          </div>
          <div v-if="isLoadingMessages" class="sv-empty-msg" role="status">
            <span class="sv-spinner" aria-hidden="true"></span>
            {{ $t('sessionViewer.loadingMessages') }}
          </div>
          <div v-else-if="messageError" class="sv-empty-msg sv-error-text" role="alert">
            {{ $t('sessionViewer.loadFailed', { error: messageError }) }}
          </div>
          <div v-else-if="!messages.length" class="sv-empty-msg" role="status">
            {{ $t(selectedSession.indexOnly ? 'sessionViewer.indexOnlyHint' : 'sessionViewer.noMessages') }}
            <button v-if="completeCopy" class="sv-btn" :disabled="deletionPending" @click="openSessionRow(completeCopy)">
              {{ $t('sessionViewer.openCompleteCopy') }}
            </button>
          </div>
          <SessionMessages
            v-else
            :key="sessionKey(selectedSession)"
            :messages="messages"
            :provider-id="selectedSession.origin"
          />
        </template>
      </div>
    </div>
  </section>
</template>

<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue';
import { invoke } from '@tauri-apps/api/core';
import type { ExternalApp, SessionSource, SessionTarget } from '../navigation';
import { ask } from '@tauri-apps/plugin-dialog';
import { useI18n } from 'vue-i18n';
import SessionMessages from './SessionMessages.vue';
import SessionExportMenu from './SessionExportMenu.vue';
import { agentTone, buildSessionTree, type Family } from '../sessionTree';

const { t } = useI18n();
const props = defineProps<{ active: boolean }>();

interface Subagent {
  name: string | null;
  parentId: string | null;
  rootId: string | null;
  withParent: boolean;
}

/**
 * Metadata for a local session before its messages are loaded
 */
interface SessionMeta {
  providerId: 'antigravity' | 'agy' | ExternalApp;
  origin: Provider | 'unknown';
  forkParentId: string | null;
  subagent: Subagent | null;
  sessionId: string;
  title: string | null;
  summary: string | null;
  projectDir: string | null;
  lastActiveAt: number | null;
  sourcePath: string;
  indexOnly: boolean;
}

/**
 * Message in a local session
 */
interface SessionMessage {
  role: string;
  content: string;
  ts: number | null;
}

interface DeleteResult {
  deleted: number;
  orphanIndexesDeleted: number;
  failures: { key: string; name: string; sourcePath: string; error: string }[];
  warnings: string[];
}

interface RecoveryStatus {
  warnings: string[];
  ccSwitchVerificationPending: boolean;
  usageMonitorCleanupPending: boolean;
  cockpitCleanupPending: boolean;
}

interface CleanOptions {
  ccSwitch: boolean;
  cockpit: boolean;
  rpcCache: boolean;
  usageMonitor: boolean;
  appCache: boolean;
}

interface OrphanHub {
  pid: number;
  startedAtMicros: number;
  generation: number;
}

type StopHubOutcome = 'stopped' | 'changed' | 'connected' | 'unverified' | 'stillRunning' | 'unavailable';

const CLEAN_OPTIONS_KEY = 'anti-power-clean-options';
const HIDE_INDEX_ONLY_KEY = 'anti-power-hide-index-only';

function loadCleanOptions(): CleanOptions {
  const options: CleanOptions = { ccSwitch: false, cockpit: false, rpcCache: false, usageMonitor: false, appCache: false };
  try {
    const saved = JSON.parse(localStorage.getItem(CLEAN_OPTIONS_KEY) ?? '{}');
    options.ccSwitch = saved?.ccSwitch === true;
    options.cockpit = saved?.cockpit === true;
    options.rpcCache = saved?.rpcCache === true;
    options.usageMonitor = saved?.usageMonitor === true;
    options.appCache = saved?.appCache === true;
  } catch {
    // Keep defaults
  }
  return options;
}

const clientIds = ['antigravity', 'agy', 'vscode'] as const;
type Provider = typeof clientIds[number] | ExternalApp;
const versions = ref<Partial<Record<Provider, string | null>>>({});
function sourceLabel(provider: Provider) {
  const name = t('sessionViewer.providers.' + provider);
  const version = versions.value[provider];
  return version ? `${name} · ${version}` : name;
}

let versionRequest = 0;
async function refreshVersions() {
  const request = ++versionRequest;
  const next = await invoke<Record<Provider, string | null>>('client_versions').catch(() => ({}));
  if (request === versionRequest) versions.value = next;
}
const originOptions = computed(() => {
  const counts = new Map<string, number>();
  for (const session of searchedSessions.value) counts.set(session.origin, (counts.get(session.origin) ?? 0) + 1);
  return [
    { value: '', label: t('sessionViewer.filterAll'), title: t('sessionViewer.filterAll'), version: null, count: searchedSessions.value.length },
    ...clientIds.map(provider => ({
      value: provider,
      label: t('sessionViewer.providersShort.' + provider),
      title: sourceLabel(provider),
      version: versions.value[provider] ?? null,
      count: counts.get(provider) ?? 0,
    })),
    { value: 'subagents', label: t('sessionViewer.subagents'), title: t('sessionViewer.subagents'),
      version: null, count: searchedSessions.value.filter(row => row.subagent).length },
    ...(sessions.value.some(session => session.origin === 'unknown') ? [{
      value: 'unknown', label: t('sessionViewer.providersShort.unknown'), title: t('sessionViewer.providers.unknown'),
      version: null, count: counts.get('unknown') ?? 0,
    }] : []),
  ];
});

const menuOpen = ref(false);
const menuRoot = ref<HTMLElement | null>(null);
const menuButton = ref<HTMLButtonElement | null>(null);
function closeMenu(restoreFocus = false) {
  if (!menuOpen.value) return;
  menuOpen.value = false;
  if (restoreFocus) menuButton.value?.focus();
}
const activeOptionCount = computed(() =>
  [hideIndexOnly.value, ...Object.values(cleanOptions.value)].filter(Boolean).length);
function closeMenuOutside(event: PointerEvent) {
  if (menuOpen.value && !menuRoot.value?.contains(event.target as Node)) menuOpen.value = false;
}

async function reveal(path: string) {
  try {
    const { revealItemInDir } = await import('@tauri-apps/plugin-opener');
    await revealItemInDir(path);
  } catch {
    // The path may no longer exist
  }
}

const sessions = ref<SessionMeta[]>([]);
const messages = ref<SessionMessage[]>([]);
const selectedSession = ref<SessionMeta | null>(null);
const checkedSessions = ref(new Set<string>());
const filterOrigin = ref('');
const externalApps = ref<ExternalApp[]>([]);
const externalSource = computed(() => externalApps.value.find(id => id === filterOrigin.value));
const externalSources = computed(() => externalApps.value.map(id => ({
  id, count: sessions.value.filter(row => row.providerId === id).length,
})));
const sessionCount = computed(() => sessions.value.length);
const searchQuery = ref('');
const searchInput = ref<HTMLInputElement | null>(null);
const linkedSession = ref<SessionTarget | null>(null);
const hideIndexOnly = ref(localStorage.getItem(HIDE_INDEX_ONLY_KEY) === 'true');
const isScanning = ref(false);
const isStoppingHub = ref(false);
const orphanHubs = ref<OrphanHub[]>([]);
const orphanHubStopSupported = ref(false);
const hubFeedback = ref<{ text: string; error: boolean } | null>(null);
const isLoadingMessages = ref(false);
const deletionPhase = ref<'confirming' | 'deleting' | null>(null);
const deletionPending = computed(() => deletionPhase.value !== null);
const isDeleting = computed(() => deletionPhase.value === 'deleting');
const scanError = ref('');
const scanWarnings = ref<string[]>([]);
const magpieStoreAvailable = ref(false);
const rpcCacheAvailable = ref(false);
const cockpitCleanupPending = ref(false);
const magpieFeedback = ref<{ text: string; error: boolean } | null>(null);
const ccSwitchVerificationPending = ref(false);
const usageMonitorCleanupPending = ref(false);
const isMac = navigator.platform.toLowerCase().includes('mac');
const messageError = ref('');
const isExporting = ref(false);
interface BatchExportResult {
  saved: number;
  firstPath: string;
  failed: number;
  remaining: number;
  issues: { name: string; sourcePath: string; reason: string }[];
}
const batchProgress = ref<{ current: number; total: number; canceled: boolean } | null>(null);
const batchResult = ref<BatchExportResult | null>(null);
const folderError = ref('');
interface ExportDirectory { path: string; custom: boolean }
const exportDirectory = ref<ExportDirectory | null>(null);
const choosingDirectory = ref(false);
const exportKey = ref('');
const exportPath = ref('');
const exportError = ref('');
const confirmationError = ref('');
const deleteResult = ref<DeleteResult | null>(null);
const feedbackStack = ref<HTMLElement | null>(null);
const batchBanner = ref<HTMLElement | null>(null);
const folderBanner = ref<HTMLElement | null>(null);
const confirmBanner = ref<HTMLElement | null>(null);
const hubFeedbackBanner = ref<HTMLElement | null>(null);
const orphanHubsBanner = ref<HTMLElement | null>(null);
const magpieBanner = ref<HTMLElement | null>(null);
const deleteBanner = ref<HTMLElement | null>(null);
const scanErrorBanner = ref<HTMLElement | null>(null);
const recoveryBanner = ref<HTMLElement | null>(null);
const ccSwitchBanner = ref<HTMLElement | null>(null);
const usageMonitorBanner = ref<HTMLElement | null>(null);
let pendingBanner: HTMLElement | null = null;

// Scroll the banner area just enough to show a new result, leaving older banners in place
function revealPendingBanner() {
  const stack = feedbackStack.value;
  if (!props.active || !stack || !pendingBanner) return;
  const banner = pendingBanner;
  if (!stack.contains(banner)) {
    pendingBanner = null;
    return;
  }
  if (!stack.clientHeight) return;
  pendingBanner = null;
  const top = banner.offsetTop;
  const bottom = top + banner.offsetHeight;
  if (top < stack.scrollTop || banner.offsetHeight > stack.clientHeight) stack.scrollTop = top;
  else if (bottom > stack.scrollTop + stack.clientHeight) stack.scrollTop = bottom - stack.clientHeight;
}

function showFeedback(banner: HTMLElement | null) {
  if (!banner) return;
  pendingBanner = banner;
  revealPendingBanner();
}

watch(() => props.active, async active => {
  if (!active) {
    closeMenu();
    return;
  }
  await nextTick();
  revealPendingBanner();
});
for (const [source, banner] of [
  [batchResult, batchBanner],
  [folderError, folderBanner],
  [confirmationError, confirmBanner],
  [hubFeedback, hubFeedbackBanner],
  [magpieFeedback, magpieBanner],
  [deleteResult, deleteBanner],
  [scanError, scanErrorBanner],
] as const) {
  watch(source, value => { if (value) showFeedback(banner.value); }, { flush: 'post' });
}
const cleanOptions = ref(loadCleanOptions());
watch(cleanOptions, options => {
  localStorage.setItem(CLEAN_OPTIONS_KEY, JSON.stringify(options));
}, { deep: true });
watch(hideIndexOnly, hide => {
  localStorage.setItem(HIDE_INDEX_ONLY_KEY, String(hide));
});
let detailRequest = 0;

function sessionKey(session: SessionMeta): string {
  return JSON.stringify([session.providerId, session.sourcePath]);
}

function sessionName(session: SessionMeta): string {
  return session.title || session.sessionId.slice(0, 12);
}

function agentLabel(agent: Subagent): string {
  return agent.name ? t('sessionViewer.namedSubagent', { name: agent.name }) : t('sessionViewer.subagent');
}

function agentTitle(agent: Subagent): string {
  return t(agent.withParent ? 'sessionViewer.subagentWithParent' : 'sessionViewer.subagentStandalone');
}

// Standalone agents get an outlined tag since they are not removed with their parent
function agentTagClass(agent: Subagent) {
  return ['sv-agent-tag', 'sv-tone-' + agentTone(agent.name), { standalone: !agent.withParent }];
}

function rowClass(session: SessionMeta) {
  const key = sessionKey(session);
  return {
    active: selectedKey.value === key,
    checked: checkedSessions.value.has(key),
    context: !matchedSessions.value.has(session),
  };
}

const sessionTree = computed(() => buildSessionTree(sessions.value));
const agentChildren = computed(() => selectedSession.value ? sessionTree.value.childrenOf(selectedSession.value) : []);
const sessionForks = computed(() => selectedSession.value ? sessionTree.value.forksOf(selectedSession.value) : []);
const sessionOwner = computed(() => {
  const selected = selectedSession.value;
  const source = selected && sessionTree.value.forkParentOf(selected);
  if (source) return { ...source, label: t('sessionViewer.forkedFrom') };
  const owner = selected && sessionTree.value.ownerOf(selected);
  return owner && { ...owner, label: t(owner.isParent ? 'sessionViewer.parentSession' : 'sessionViewer.rootSession') };
});

function indexLabel(session: SessionMeta): string {
  if (session.providerId === 't3code' || session.providerId === 'magpie') return t('sessionViewer.indexOnlyShort');
  return t('sessionViewer.indexOnly', { store: t('sessionViewer.stores.' + session.providerId) });
}

const selectedKey = computed(() => selectedSession.value ? sessionKey(selectedSession.value) : null);
const completeCopy = computed(() => {
  if (!selectedSession.value?.indexOnly) return null;
  const id = selectedSession.value.sessionId.toLowerCase();
  const copies = sessions.value.filter(row => !row.indexOnly && row.sessionId.toLowerCase() === id);
  return copies.length === 1 ? copies[0] : null;
});
const checkedCount = computed(() => checkedSessions.value.size);
const actionsBusy = computed(() => isScanning.value || deletionPending.value || isStoppingHub.value
  || isExporting.value || choosingDirectory.value || !!batchProgress.value);

function matchesTarget(row: SessionMeta, target: SessionTarget) {
  if (row.sessionId.toLowerCase() !== target.id) return false;
  if (target.provider === 'vscode') return row.origin === 'vscode';
  if (target.provider && row.providerId !== target.provider) return false;
  if (!target.profile) return true;
  const path = row.sourcePath;
  const separator = Math.max(path.lastIndexOf('/'), path.lastIndexOf('\\'));
  const directory = path.slice(0, separator);
  const normalized = path[separator] === '\\' ? directory.replace(/\\/g, '/') : directory;
  return normalized.endsWith(`/.cc-switch/agy/${target.profile}/antigravity-cli/conversations`);
}

// Every filter except the source, so the source tiles can show counts
const searchedSessions = computed(() => {
  const target = linkedSession.value;
  if (target) return sessions.value.filter(row => matchesTarget(row, target));
  const query = searchQuery.value.trim().toLowerCase();
  const matchesId = query && sessions.value.some(session => session.sessionId.toLowerCase() === query);
  return sessions.value.filter(session => {
    if (matchesId) return session.sessionId.toLowerCase() === query;
    if (hideIndexOnly.value && session.indexOnly) return false;
    if (!query) return true;
    return [session.title, session.summary, session.projectDir, session.sessionId, session.subagent?.name]
      .some(value => value?.toLowerCase().includes(query));
  });
});

const filteredSessions = computed(() => {
  if (filterOrigin.value === 'subagents') return searchedSessions.value.filter(row => row.subagent);
  if (filterOrigin.value) return searchedSessions.value.filter(row => row.origin === filterOrigin.value);
  return searchedSessions.value;
});

const matchedSessions = computed(() => new Set(filteredSessions.value));
const checkedRows = computed(() => filteredSessions.value.filter(row => checkedSessions.value.has(sessionKey(row))));
function canDelete(row: SessionMeta) {
  return row.providerId !== 'magpie' && (row.providerId !== 't3code' || row.indexOnly);
}
const deletableRows = computed(() => checkedRows.value.filter(canDelete));
const canBatchExport = computed(() => checkedRows.value.some(row => !row.indexOnly));
const searching = computed(() => Boolean(searchQuery.value.trim()));
const treeRows = computed(() => {
  if (!searching.value) return filteredSessions.value;
  if (!hideIndexOnly.value) return sessions.value;
  // An exact ID match can still reveal an index-only row
  return sessions.value.filter(row => !row.indexOnly || matchedSessions.value.has(row));
});
const families = computed(() => {
  const rows = treeRows.value;
  const tree = rows.length === sessions.value.length ? sessionTree.value : buildSessionTree(rows);
  return tree.families(matchedSessions.value);
});
const listedByKey = computed(() => {
  const listed = new Map<string, SessionMeta>();
  for (const { root, members } of families.value) {
    listed.set(sessionKey(root), root);
    for (const { row } of members) listed.set(sessionKey(row), row);
  }
  return listed;
});

const groupKeys = ['today', 'yesterday', 'week', 'earlier'] as const;
const groupedSessions = computed(() => {
  const today = new Date();
  today.setHours(0, 0, 0, 0);
  const startOfToday = today.getTime();
  const startOfYesterday = new Date(today).setDate(today.getDate() - 1);
  const startOfWeek = new Date(today).setDate(today.getDate() - 6);
  const groups = groupKeys.map(key => ({ key, items: [] as Family<SessionMeta>[] }));
  for (const family of families.value) {
    const ts = family.lastActiveAt ?? 0;
    const index = ts >= startOfToday ? 0 : ts >= startOfYesterday ? 1 : ts >= startOfWeek ? 2 : 3;
    groups[index].items.push(family);
  }
  return groups.filter(group => group.items.length);
});

const familyOpen = ref(new Map<string, boolean>());
const searchFamilyOpen = ref(new Map<string, boolean>());
const currentFamilyOpen = computed(() => searching.value ? searchFamilyOpen.value : familyOpen.value);
watch(searchQuery, () => searchFamilyOpen.value.clear(), { flush: 'sync' });
function isExpanded(family: Family<SessionMeta>): boolean {
  return currentFamilyOpen.value.get(sessionKey(family.root)) ?? searching.value;
}
function toggleFamily(family: Family<SessionMeta>) {
  currentFamilyOpen.value.set(sessionKey(family.root), !isExpanded(family));
}
function familyRowTime(family: Family<SessionMeta>) {
  return isExpanded(family) ? family.root.lastActiveAt : family.lastActiveAt;
}
function familyNames(family: Family<SessionMeta>): string[] {
  const names = new Set(family.members.map(member => member.row.subagent?.name || t('sessionViewer.subagent')));
  return [...names].slice(0, 3);
}
function checkedMembers(family: Family<SessionMeta>): number {
  return family.members.filter(member => checkedSessions.value.has(sessionKey(member.row))).length;
}
// Reveal a selected subagent inside its family
watch([selectedKey, families], ([key]) => {
  const family = key && families.value.find(item => item.members.some(member => sessionKey(member.row) === key));
  if (family) currentFamilyOpen.value.set(sessionKey(family.root), true);
});

const isAllChecked = computed(() =>
  filteredSessions.value.length > 0 &&
  filteredSessions.value.every(session => checkedSessions.value.has(sessionKey(session))),
);

watch([filterOrigin, searchQuery, hideIndexOnly, linkedSession], () => {
  checkedSessions.value.clear();
  if (selectedKey.value && !listedByKey.value.has(selectedKey.value)) {
    void selectSession(null);
  }
}, { flush: 'sync' });

let pendingSession: SessionTarget | null = null;
let linkNeedsScan = false;
let disposed = false;

function cancelPendingSession() {
  pendingSession = null;
  linkNeedsScan = false;
}

function editFilters() {
  cancelPendingSession();
  linkedSession.value = null;
}

function clearSearch() {
  editFilters();
  searchQuery.value = '';
  searchInput.value?.focus();
}

function showSource(source: SessionSource) {
  if (deletionPending.value || source === (externalSource.value ?? 'sessions')) return;
  editFilters();
  closeMenu();
  searchQuery.value = '';
  filterOrigin.value = source === 'sessions' ? '' : source;
}

function scanPendingSession() {
  if (linkNeedsScan && !actionsBusy.value) void scanSessions();
}

function openSession(target: SessionTarget) {
  pendingSession = { ...target };
  linkNeedsScan = true;
  scanPendingSession();
}

defineExpose({ openSession, cancelPendingSession, showSource, sessionCount, externalSources, externalSource, deletionPending, actionsBusy });
onMounted(() => {
  document.addEventListener('pointerdown', closeMenuOutside);
  void scanSessions();
  void invoke<ExportDirectory>('get_export_directory').then(dir => {
    if (!disposed) exportDirectory.value ??= dir;
  }).catch(() => { /* A new folder can still be selected */ });
});
onUnmounted(() => {
  disposed = true;
  cancelPendingSession();
  detailRequest++;
  versionRequest++;
  document.removeEventListener('pointerdown', closeMenuOutside);
});

function errorMessage(error: unknown): string {
  if (typeof error === 'string' && error) return error;
  if (error && typeof error === 'object' && 'message' in error &&
      typeof error.message === 'string' && error.message) {
    return error.message;
  }
  return t('app.error.unknown');
}

async function refreshSessions() {
  if (actionsBusy.value) return;
  // Automatic scans after an action must leave its result visible
  batchResult.value = null;
  folderError.value = '';
  confirmationError.value = '';
  hubFeedback.value = null;
  magpieFeedback.value = null;
  deleteResult.value = null;
  const previousWarnings = scanWarnings.value;
  const previousHubs = orphanHubs.value;
  const ccSwitchWasPending = ccSwitchVerificationPending.value;
  const usageMonitorWasPending = usageMonitorCleanupPending.value;
  await scanSessions({ sweepUsageMonitor: cleanOptions.value.usageMonitor });
  if (scanError.value) return;
  await nextTick();
  if (scanWarnings.value.some(warning => !previousWarnings.includes(warning))) {
    showFeedback(recoveryBanner.value);
  } else if (orphanHubs.value.some(hub => !previousHubs.some(previous =>
    previous.pid === hub.pid && previous.generation === hub.generation
      && previous.startedAtMicros === hub.startedAtMicros,
  ))) {
    showFeedback(orphanHubsBanner.value);
  } else if (!ccSwitchWasPending && ccSwitchVerificationPending.value) {
    showFeedback(ccSwitchBanner.value);
  } else if (!usageMonitorWasPending && usageMonitorCleanupPending.value) {
    showFeedback(usageMonitorBanner.value);
  }
}

async function scanSessions({ sweepUsageMonitor = false, clearInventoryOnError = false } = {}) {
  if (disposed || isScanning.value) return;
  const target = pendingSession;
  linkNeedsScan = false;
  const previousDetailRequest = detailRequest;
  isScanning.value = true;
  void refreshVersions();
  scanError.value = '';
  try {
    const result = await invoke<RecoveryStatus & {
      sessions: SessionMeta[];
      externalApps: ExternalApp[];
      magpieStoreAvailable: boolean;
      rpcCacheAvailable: boolean;
      orphanHubs: OrphanHub[];
      orphanHubStopSupported: boolean;
    }>('scan_sessions', { sweepUsageMonitor });
    if (disposed) return;
    externalApps.value = result.externalApps;
    magpieStoreAvailable.value = result.magpieStoreAvailable;
    // Filter T3 Code and Magpie by store regardless of the recorded client
    sessions.value = result.sessions.map(row =>
      row.providerId === 'magpie' || row.providerId === 't3code' ? { ...row, origin: row.providerId } : row);
    if (!externalSource.value && !originOptions.value.some(option => option.value === filterOrigin.value)) {
      filterOrigin.value = '';
    }
    rpcCacheAvailable.value = result.rpcCacheAvailable;
    cockpitCleanupPending.value = result.cockpitCleanupPending;
    orphanHubs.value = result.orphanHubs;
    orphanHubStopSupported.value = result.orphanHubStopSupported;
    scanWarnings.value = result.warnings;
    ccSwitchVerificationPending.value = result.ccSwitchVerificationPending;
    usageMonitorCleanupPending.value = result.usageMonitorCleanupPending;

    if (checkedSessions.value.size) {
      const filteredKeys = new Set(filteredSessions.value.map(sessionKey));
      for (const key of checkedSessions.value) {
        if (!filteredKeys.has(key)) checkedSessions.value.delete(key);
      }
    }
    if (target && target === pendingSession) {
      cancelPendingSession();
      searchQuery.value = target.id;
      linkedSession.value = target;
      const matches = searchedSessions.value;
      const fullCopies = matches.filter(row => !row.indexOnly);
      const candidates = fullCopies.length ? fullCopies : matches;
      const match = candidates.length === 1 ? candidates[0] : null;
      // A store link can match multiple indexes whose originating client differs from the store
      filterOrigin.value = (target.provider && match?.origin) || (matches.length ? '' : target.provider ?? '');
      void selectSession(match);
    } else if (selectedKey.value) {
      const current = listedByKey.value.get(selectedKey.value);
      if (!current || (detailRequest === previousDetailRequest && !pendingSession)) void selectSession(current ?? null);
      else selectedSession.value = current;
    }
  } catch (error) {
    if (disposed) return;
    if (clearInventoryOnError) {
      // A committed deletion can also remove unselected descendants and index entries
      sessions.value = [];
      checkedSessions.value.clear();
      void selectSession(null);
    }
    orphanHubs.value = [];
    orphanHubStopSupported.value = false;
    magpieStoreAvailable.value = false;
    scanError.value = errorMessage(error);
  } finally {
    isScanning.value = false;
    // A link received during the scan may refer to a session outside its snapshot
    scanPendingSession();
  }
}

async function stopOrphanHub(hub: OrphanHub) {
  if (actionsBusy.value || !orphanHubStopSupported.value) return;
  isStoppingHub.value = true;
  hubFeedback.value = null;
  try {
    const confirmed = await ask(t('sessionViewer.orphanHubConfirm', { pid: hub.pid }), {
      title: t('sessionViewer.stopOrphanHub'),
      kind: 'warning',
      okLabel: t('sessionViewer.stopOrphanHub'),
      cancelLabel: t('sessionViewer.cancel'),
    });
    if (!confirmed || disposed) return;
    const outcome = await invoke<StopHubOutcome>('stop_orphan_hub', { hub });
    if (disposed) return;
    hubFeedback.value = {
      text: t('sessionViewer.orphanHubOutcome.' + outcome, { pid: hub.pid }),
      error: outcome !== 'stopped' && outcome !== 'changed',
    };
    await scanSessions();
  } catch (error) {
    if (disposed) return;
    hubFeedback.value = {
      text: t('sessionViewer.orphanHubFailed', { pid: hub.pid, error: errorMessage(error) }),
      error: true,
    };
    await scanSessions();
  } finally {
    isStoppingHub.value = false;
    scanPendingSession();
  }
}

function loadMessages({ providerId, sourcePath }: SessionMeta) {
  return invoke<SessionMessage[]>('load_session_messages', { providerId, sourcePath });
}

async function selectSession(session: SessionMeta | null) {
  // Only the most recent detail request can update the pane
  const request = ++detailRequest;
  selectedSession.value = session;
  messages.value = [];
  messageError.value = '';
  isLoadingMessages.value = session !== null;
  if (!session) return;

  try {
    const loaded = await loadMessages(session);
    if (request === detailRequest) messages.value = loaded;
  } catch (error) {
    if (request === detailRequest) messageError.value = errorMessage(error);
  } finally {
    if (request === detailRequest) isLoadingMessages.value = false;
  }
}

function openSessionRow(session: SessionMeta) {
  cancelPendingSession();
  if (!listedByKey.value.has(sessionKey(session))) {
    linkedSession.value = null;
    filterOrigin.value = session.origin;
    searchQuery.value = session.sessionId;
  }
  void selectSession(session);
}

function transcriptMarkdown(session: SessionMeta, title: string, transcript: SessionMessage[]) {
  const sections = [
    '# ' + title,
    t('sessionViewer.providers.' + session.origin) + ' · ' + t('sessionViewer.sessionId', { id: session.sessionId }),
  ];
  if (session.subagent) sections.push(agentLabel(session.subagent));
  for (const message of transcript) {
    const date = message.ts === null ? null : new Date(message.ts);
    const time = date && Number.isFinite(date.getTime()) ? ' · ' + date.toISOString() : '';
    sections.push('## ' + t('sessionViewer.roles.' + message.role) + time, message.content);
  }
  return sections.join('\n\n') + '\n';
}

async function chooseExportDirectory(restoreDefault: boolean) {
  choosingDirectory.value = true;
  folderError.value = '';
  try {
    const dir = await invoke<ExportDirectory | null>('configure_export_directory', { restoreDefault });
    if (dir && !disposed) {
      exportDirectory.value = dir;
      exportPath.value = '';
      exportError.value = '';
      batchResult.value = null;
    }
  } catch (error) {
    if (!disposed) folderError.value = errorMessage(error);
  } finally {
    choosingDirectory.value = false;
    scanPendingSession();
  }
}

function saveSession(session: SessionMeta, format: 'md' | 'zip', transcript: SessionMessage[]) {
  const title = session.title?.replace(/\s+/g, ' ').trim() || session.sessionId;
  return format === 'zip'
    ? invoke<string>('export_session_archive', { title, providerId: session.providerId, sourcePath: session.sourcePath })
    : invoke<string>('export_session_markdown', { title, markdown: transcriptMarkdown(session, title, transcript) });
}

async function exportSession(format: string) {
  const session = selectedSession.value;
  if (!session || session.indexOnly || actionsBusy.value) return;
  if (format === 'folder' || format === 'downloads') return chooseExportDirectory(format === 'downloads');
  if (format !== 'zip' && (format !== 'md' || !messages.value.length)) return;
  exportKey.value = sessionKey(session);
  isExporting.value = true;
  folderError.value = '';
  exportPath.value = '';
  exportError.value = '';
  try {
    exportPath.value = await saveSession(session, format, messages.value);
  } catch (error) {
    exportError.value = t('sessionViewer.exportFailed', { error: errorMessage(error) });
  } finally {
    isExporting.value = false;
    scanPendingSession();
  }
}

async function batchExport(format: string) {
  if (disposed || actionsBusy.value || !checkedCount.value) return;
  if (format === 'folder' || format === 'downloads') return chooseExportDirectory(format === 'downloads');
  if ((format !== 'md' && format !== 'zip') || !canBatchExport.value) return;

  // Snapshot the selection and load at most one transcript at a time
  const targets = checkedRows.value;
  const result: BatchExportResult = { saved: 0, firstPath: '', failed: 0, remaining: 0, issues: [] };
  batchProgress.value = { current: 0, total: targets.length, canceled: false };
  batchResult.value = null;
  folderError.value = '';
  try {
    for (const session of targets) {
      if (disposed) return;
      if (batchProgress.value.canceled) {
        result.remaining = targets.length - batchProgress.value.current;
        break;
      }
      batchProgress.value.current++;
      const issue = (reason: string) => result.issues.push({
        name: sessionName(session), sourcePath: session.sourcePath, reason,
      });
      if (session.indexOnly) {
        issue(t('sessionViewer.exportIndexOnly'));
        continue;
      }
      try {
        const transcript = format === 'md' ? await loadMessages(session) : [];
        if (disposed) return;
        if (format === 'md' && !transcript.length) {
          issue(t('sessionViewer.noMessages'));
          continue;
        }
        const path = await saveSession(session, format, transcript);
        result.firstPath ||= path;
        result.saved++;
      } catch (error) {
        result.failed++;
        issue(t('sessionViewer.exportFailed', { error: errorMessage(error) }));
      }
    }
    if (!disposed) batchResult.value = result;
  } finally {
    batchProgress.value = null;
    scanPendingSession();
  }
}

/**
 * Format a timestamp with the viewer's localized relative time labels
 * @param ts - Unix timestamp in milliseconds
 * @returns Relative time text, or an empty string when absent
 */
function formatRelativeTime(ts: number | null | undefined): string {
  if (!ts) return '';

  const now = Date.now();
  const diff = now - ts;
  const minutes = Math.floor(diff / 60000);

  if (minutes < 1) return t('sessionViewer.timeAgo.justNow');
  if (minutes < 60) return t('sessionViewer.timeAgo.minutesAgo', { n: minutes });

  const hours = Math.floor(minutes / 60);
  if (hours < 24) return t('sessionViewer.timeAgo.hoursAgo', { n: hours });

  const days = Math.floor(hours / 24);
  if (days < 7) return t('sessionViewer.timeAgo.daysAgo', { n: days });

  const weeks = Math.floor(days / 7);
  if (weeks < 5) return t('sessionViewer.timeAgo.weeksAgo', { n: weeks });

  const months = Math.floor(days / 30);
  return t('sessionViewer.timeAgo.monthsAgo', { n: months });
}

/**
 * Handle both Windows and Unix path separators
 * @param p - Session file or directory path
 * @returns Final path component, or the original path if empty
 */
function pathBasename(p: string): string {
  const parts = p.replace(/\\/g, '/').split('/');
  return parts[parts.length - 1] || p;
}

function toggleCheck(key: string) {
  if (checkedSessions.value.has(key)) {
    checkedSessions.value.delete(key);
  } else {
    checkedSessions.value.add(key);
  }
}

function toggleAllChecked() {
  checkedSessions.value = isAllChecked.value
    ? new Set()
    : new Set(filteredSessions.value.map(sessionKey));
}

function deleteSelectedSession() {
  if (!selectedSession.value || !canDelete(selectedSession.value)) return;
  const session = selectedSession.value;
  const id = session.sessionId.toLowerCase();
  const hasOtherSources = sessions.value.some(other =>
    other.sessionId.toLowerCase() === id &&
    other.sourcePath !== session.sourcePath && !other.indexOnly,
  );
  const message = t('sessionViewer.deleteConfirmMessage', {
    name: sessionName(session),
    path: session.sourcePath,
  });
  const scope = hasOtherSources
    ? [message, t('sessionViewer.deleteOtherSources')].join('\n\n')
    : message;
  void deleteSessions([session], scope);
}

function batchDelete() {
  const selected = deletableRows.value;
  if (!selected.length) return;
  const skipped = checkedRows.value.length - selected.length;
  const message = t('sessionViewer.batchDeleteConfirmMessage', { count: selected.length });
  void deleteSessions(selected, skipped ? message + '\n\n' + t('sessionViewer.skipReadOnly', { count: skipped }) : message);
}

async function confirmDeletion(message: string): Promise<boolean> {
  try {
    const confirmed = await ask(message, {
      title: t('sessionViewer.deleteConfirmTitle'),
      kind: 'warning',
      okLabel: t('sessionViewer.confirmDelete'),
      cancelLabel: t('sessionViewer.cancel'),
    });
    return confirmed && !disposed;
  } catch (error) {
    if (!disposed) confirmationError.value = errorMessage(error);
    return false;
  }
}

function recordPendingCleanup(result: RecoveryStatus) {
  ccSwitchVerificationPending.value ||= result.ccSwitchVerificationPending;
  usageMonitorCleanupPending.value ||= result.usageMonitorCleanupPending;
  cockpitCleanupPending.value ||= result.cockpitCleanupPending;
}

async function cleanMagpieProbes() {
  if (actionsBusy.value) return;
  deletionPhase.value = 'confirming';
  confirmationError.value = '';
  magpieFeedback.value = null;
  try {
    const preview = await invoke<{ store: string; ids: string[] } | null>('preview_magpie_probes');
    if (disposed) return;
    if (!preview?.ids.length) {
      magpieFeedback.value = { text: t('sessionViewer.noMagpieProbes'), error: false };
      return;
    }
    const { store, ids } = preview;
    const message = t('sessionViewer.confirmMagpieProbes', { count: ids.length, store });
    if (!await confirmDeletion(message)) return;

    deletionPhase.value = 'deleting';
    deleteResult.value = null;
    const result = await invoke<RecoveryStatus>('delete_magpie_probes', { ids, store });
    if (disposed) return;
    recordPendingCleanup(result);
    deleteResult.value = { deleted: ids.length, orphanIndexesDeleted: 0, failures: [], warnings: result.warnings };
    await scanSessions();
  } catch (error) {
    if (!disposed) magpieFeedback.value = { text: t('sessionViewer.cleanMagpieFailed', { error: errorMessage(error) }), error: true };
  } finally {
    deletionPhase.value = null;
    scanPendingSession();
  }
}

async function deleteSessions(targets: SessionMeta[], message: string) {
  if (actionsBusy.value) return;
  deletionPhase.value = 'confirming';
  confirmationError.value = '';
  magpieFeedback.value = null;
  try {
    const sessionsToDelete = targets.map(({ providerId, sourcePath, sessionId, indexOnly }) => ({
      providerId, sourcePath, sessionId, indexOnly,
    }));
    const options = { ...cleanOptions.value };
    if (targets.every(row => row.providerId === 't3code')) {
      options.appCache = options.ccSwitch = options.usageMonitor = options.rpcCache = false;
    }
    const preview = await invoke<{
      subagentCount: number;
      matchingIndexCount: number;
      matchingIndexes: { providerId: string }[];
      orphanIndexes: { sourcePath: string }[];
      indexWarning: string | null;
      cascadeWarnings: string[];
      skippedMatching: string[];
    }>('preview_session_deletion', { sessions: sessionsToDelete });
    if (disposed) return;
    const extras = [
      preview.subagentCount > 0 && t('sessionViewer.confirmSubagents', { count: preview.subagentCount }),
      preview.matchingIndexCount > 0 && t('sessionViewer.confirmMatchingIndexes', { count: preview.matchingIndexCount }),
      preview.orphanIndexes.length > 0 && t('sessionViewer.confirmOrphanIndexes', { count: preview.orphanIndexes.length }),
      preview.cascadeWarnings.length > 0 && t('sessionViewer.cascadePreviewFailed', { error: preview.cascadeWarnings.join('\n') }),
      preview.skippedMatching.length > 0 && t('sessionViewer.skippedMatching', { records: preview.skippedMatching.join('\n') }),
      preview.indexWarning && t('sessionViewer.orphanScanFailed', { error: preview.indexWarning }),
      (targets.some(row => row.providerId === 't3code') || preview.matchingIndexes.some(row => row.providerId === 't3code'))
        && t('sessionViewer.confirmT3Indexes'),
      options.cockpit && t('sessionViewer.confirmCockpit'),
      options.rpcCache && t('sessionViewer.confirmRpc'),
      options.appCache && t('sessionViewer.confirmAppCache'),
      options.ccSwitch && t('sessionViewer.confirmCcSwitch'),
      options.usageMonitor && t('sessionViewer.confirmUsageMonitor'),
    ].filter(Boolean);
    if (!await confirmDeletion([message, ...extras].join('\n\n'))) return;

    deletionPhase.value = 'deleting';
    deleteResult.value = null;
    const deleted = new Set<string>();
    const failures: DeleteResult['failures'] = [];
    // The backend reports an error per selected session and warnings for extra index cleanups
    let errors: (string | null)[];
    let warnings: string[] = [];
    let orphanIndexesDeleted = 0;
    try {
      const result = await invoke<RecoveryStatus & {
        errors: (string | null)[];
        orphanIndexesDeleted: number;
      }>('delete_sessions', {
        sessions: sessionsToDelete,
        preview,
        changeDialog: {
          title: t('sessionViewer.deleteConfirmTitle'),
          sessions: t('sessionViewer.changedSubagents'),
          indexes: t('sessionViewer.changedIndexes'),
          confirm: t('sessionViewer.confirmDelete'),
          cancel: t('sessionViewer.cancel'),
          skipped: t('sessionViewer.changedDeleteSkipped'),
        },
        options,
      });
      if (disposed) return;
      ({ errors, warnings, orphanIndexesDeleted } = result);
      recordPendingCleanup(result);
    } catch (error) {
      if (disposed) return;
      errors = targets.map(() => errorMessage(error));
    }
    targets.forEach((session, index) => {
      const key = sessionKey(session);
      const error = errors[index];
      if (error) {
        failures.push({ key, name: sessionName(session), sourcePath: session.sourcePath, error });
      } else {
        deleted.add(key);
      }
    });

    sessions.value = sessions.value.filter(session => !deleted.has(sessionKey(session)));
    for (const key of deleted) checkedSessions.value.delete(key);
    if (selectedKey.value && deleted.has(selectedKey.value)) void selectSession(null);

    deleteResult.value = { deleted: deleted.size, orphanIndexesDeleted, failures, warnings };
    await scanSessions({ clearInventoryOnError: deleted.size > 0 || orphanIndexesDeleted > 0 });
  } catch (error) {
    if (!disposed) confirmationError.value = errorMessage(error);
  } finally {
    deletionPhase.value = null;
    scanPendingSession();
  }
}
</script>

<style scoped>
.sv-panel {
  container-type: inline-size;
  display: flex;
  flex-direction: column;
  gap: 10px;
  flex: 1;
  min-height: 0;
  min-width: 0;
}

.sv-sr-only {
  position: absolute;
  width: 1px;
  height: 1px;
  overflow: hidden;
  clip-path: inset(50%);
  white-space: nowrap;
}

.sv-panel svg {
  fill: none;
  stroke: currentColor;
  stroke-width: 1.4;
  stroke-linecap: round;
  stroke-linejoin: round;
  flex-shrink: 0;
}

.sv-panel button:disabled,
.sv-panel input:disabled {
  opacity: 0.5;
  cursor: not-allowed;
}

/* Toolbar */
.sv-header {
  display: flex;
  justify-content: space-between;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px 12px;
  flex-shrink: 0;
}

.sv-title {
  font-size: 17px;
  line-height: 32px;
  font-weight: 650;
  letter-spacing: -0.01em;
  color: var(--ag-text-strong);
}

.sv-header-tools {
  display: flex;
  align-items: center;
  justify-content: flex-end;
  flex: 0 1 auto;
  min-width: 0;
  margin-inline-start: auto;
  gap: 8px;
}

.sv-header-tools > .sv-btn,
.sv-menu {
  flex-shrink: 0;
}

.sv-tabs {
  display: flex;
  align-self: flex-start;
  overflow-x: auto;
  scrollbar-width: none;
  gap: 2px;
  flex-shrink: 0;
  max-width: 100%;
  padding: 3px;
  border-radius: 17px;
  background: var(--ag-surface-2);
  box-shadow: inset 0 0 0 1px var(--ag-border);
}

.sv-tab {
  position: relative;
  display: inline-flex;
  align-items: center;
  gap: 6px;
  height: 28px;
  padding: 0 12px;
  border-radius: var(--radius-pill);
  font-size: 12.5px;
  font-weight: 500;
  color: var(--ag-text-secondary);
  white-space: nowrap;
  cursor: pointer;
  transition: color var(--transition-fast), background var(--transition-fast), box-shadow var(--transition-fast);
}

.sv-tab:hover:not(.disabled):not(.active) {
  color: var(--ag-text-strong);
  background: var(--ag-hover);
}

.sv-tab.active {
  background: var(--ag-surface);
  box-shadow: var(--ag-shadow-sm), inset 0 0 0 1px var(--ag-border);
  color: var(--ag-text-strong);
  font-weight: 600;
}

.sv-tab.disabled {
  opacity: 0.5;
  cursor: not-allowed;
}

.sv-tab:has(input:focus-visible) {
  outline: 2px solid var(--ag-accent);
  outline-offset: 1px;
}

.sv-tab:has(.sv-tab-version) {
  min-width: 0;
}

.sv-tab-version {
  max-width: 9ch;
  overflow: hidden;
  text-overflow: ellipsis;
  font-family: var(--ag-font-mono);
  font-size: 10px;
  font-weight: 400;
  color: var(--ag-text-tertiary);
}

.sv-tab-count {
  flex-shrink: 0;
  min-width: 18px;
  padding: 0 5px;
  border-radius: var(--radius-pill);
  background: var(--ag-hover);
  font-size: 10.5px;
  font-weight: 600;
  line-height: 16px;
  text-align: center;
  color: var(--ag-text-secondary);
}

.sv-tab.active .sv-tab-count {
  background: var(--ag-accent-solid);
  color: #fff;
}

.sv-menu {
  position: relative;
}

.sv-btn-count {
  min-width: 17px;
  padding: 0 5px;
  border-radius: var(--radius-pill);
  background: var(--ag-accent-solid);
  font-size: 10.5px;
  font-weight: 600;
  line-height: 17px;
  text-align: center;
  color: #fff;
}

.sv-menu-panel {
  position: absolute;
  top: calc(100% + 6px);
  right: 0;
  z-index: 20;
  width: max-content;
  max-width: min(320px, 80vw);
  max-height: calc(100vh - 140px);
  overflow-y: auto;
  padding: 6px;
  border-radius: var(--radius-lg);
  background: var(--ag-surface-elevated);
  box-shadow: var(--ag-shadow-lg), inset 0 0 0 1px var(--ag-border-hover);
  animation: fadeIn 0.14s ease-out;
}

.sv-menu-item {
  display: flex;
  align-items: center;
  gap: 9px;
  width: 100%;
  padding: 7px 10px;
  border-radius: var(--radius-sm);
  font-size: 12.5px;
  color: var(--ag-text);
  text-align: left;
  cursor: pointer;
}

.sv-menu-item:hover:not(:has(:disabled)):not(:disabled) {
  background: var(--ag-hover);
}

.sv-menu-heading {
  margin-top: 4px;
  padding: 7px 10px 3px;
  border-top: 1px solid var(--ag-border);
  font-size: 11px;
  color: var(--ag-text-tertiary);
}

.sv-menu-divider {
  height: 1px;
  margin: 4px 0;
  background: var(--ag-border);
}

.sv-menu-action {
  color: var(--ag-error);
}

.sv-search {
  position: relative;
  display: flex;
  align-items: center;
  width: 190px;
  min-width: 120px;
  flex: 0 1 auto;
}

.sv-search svg {
  position: absolute;
  left: 11px;
  width: 14px;
  height: 14px;
  color: var(--ag-text-muted);
  pointer-events: none;
}

.sv-search input {
  width: 100%;
  height: 32px;
  padding: 0 12px 0 32px;
  border-radius: var(--radius-pill);
  background: var(--ag-surface);
  box-shadow: var(--ag-shadow-card), inset 0 0 0 1px var(--ag-border);
  font-size: 12.5px;
  outline: none;
  transition: box-shadow var(--transition-fast);
}

.sv-search input::placeholder {
  color: var(--ag-text-muted);
}

.sv-search input:focus {
  box-shadow: inset 0 0 0 1px var(--ag-border-active), var(--ag-ring);
}

.sv-search input::-webkit-search-cancel-button { display: none; }
.sv-search input:not(:placeholder-shown) { padding-right: 32px; }
.sv-search:focus-within svg { color: var(--ag-accent); }

.sv-clear-search {
  position: absolute;
  right: 7px;
  width: 18px;
  border-radius: 50%;
  line-height: 18px;
  background: var(--ag-surface-3);
  color: var(--ag-text-secondary);
  cursor: pointer;
}

.sv-clear-search:hover { color: var(--ag-accent); background: var(--ag-accent-subtle); }

.sv-btn {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  height: 32px;
  padding: 0 14px;
  border-radius: var(--radius-pill);
  background: var(--ag-surface);
  box-shadow: var(--ag-shadow-card), inset 0 0 0 1px var(--ag-border);
  font-size: 12.5px;
  font-weight: 500;
  color: var(--ag-text-strong);
  cursor: pointer;
  transition: background var(--transition-fast);
}

.sv-btn svg {
  width: 14px;
  height: 14px;
}

.sv-btn:hover:not(:disabled) {
  background: var(--ag-surface-2);
}

.spinning {
  animation: spin 0.9s linear infinite;
}

/* Banners share one scroll area so they cannot squeeze out the sessions */
.sv-feedback-stack {
  /* Banner offsets are measured from the stack */
  position: relative;
  display: flex;
  flex-direction: column;
  gap: 8px;
  flex: 0 1 auto;
  min-height: 0;
  overflow-y: auto;
}

.sv-feedback-stack:empty {
  display: none;
}

.sv-feedback {
  flex-shrink: 0;
  padding: 9px 14px 9px 16px;
  border-radius: var(--radius-md);
  background: var(--ag-success-subtle);
  box-shadow: inset 3px 0 0 var(--ag-success);
  color: var(--ag-text-strong);
  font-size: 12.5px;
  overflow-wrap: anywhere;
  animation: fadeIn 0.2s ease-out;
}

.sv-feedback ul {
  list-style: disc;
  padding-left: 20px;
  margin: 4px 0 0;
}

.sv-feedback summary {
  cursor: pointer;
  margin-top: 4px;
}

.sv-feedback:has(.sv-feedback-row > .sv-btn) {
  padding-block: 6px;
}

.sv-feedback-row {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 6px 12px;
}

.sv-feedback-row > span {
  flex: 1 1 16rem;
  min-width: 0;
}

.sv-feedback-row > .sv-btn {
  flex-shrink: 0;
  height: 26px;
  margin-inline-start: auto;
  padding-inline: 10px;
}

.sv-feedback-row + .sv-feedback-row {
  margin-top: 6px;
}

.sv-notice {
  background: var(--ag-bronze-subtle);
  box-shadow: inset 3px 0 0 var(--ag-bronze);
  color: var(--ag-text-secondary);
}

.sv-error {
  background: var(--ag-error-subtle);
  box-shadow: inset 3px 0 0 var(--ag-error);
}

/* Cards */
.sv-body {
  display: flex;
  gap: 12px;
  flex: 1 0 auto;
  min-height: 210px;
  height: 0;
}

.sv-card {
  display: flex;
  flex-direction: column;
  min-height: 0;
  min-width: 0;
  overflow: hidden;
  border-radius: var(--radius-xl);
  background: var(--ag-surface);
  box-shadow: var(--ag-shadow-card), inset 0 0 0 1px var(--ag-border);
}

/* Session list */
.sv-list-pane {
  container-type: inline-size;
  width: 38%;
  max-width: 330px;
  min-width: 230px;
  flex-shrink: 0;
}

.sv-list-meta {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 4px 12px;
  flex-wrap: wrap;
  min-height: 42px;
  padding: 8px 14px 6px 16px;
  flex-shrink: 0;
}

.sv-count {
  font-size: 12px;
  font-weight: 600;
  color: var(--ag-text-secondary);
}

.sv-select-all {
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: 11.5px;
  color: var(--ag-text-tertiary);
  cursor: pointer;
}

.sv-empty {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 8px;
  padding: 36px 16px;
  text-align: center;
  color: var(--ag-text-muted);
  font-size: 13px;
}

.sv-spinner {
  width: 14px;
  height: 14px;
  border-radius: 50%;
  border: 2px solid var(--ag-border-hover);
  border-top-color: var(--ag-accent);
  animation: spin 0.8s linear infinite;
}

.sv-list {
  flex: 1;
  overflow-y: auto;
  padding: 0 8px 8px;
}

.sv-group + .sv-group {
  margin-top: 4px;
}

.sv-group-label {
  position: sticky;
  top: 0;
  z-index: 1;
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 6px 8px 4px;
  background: var(--ag-surface);
  font-size: 11px;
  font-weight: 600;
  letter-spacing: 0.02em;
  color: var(--ag-text-tertiary);
}

.sv-group-count {
  font-weight: 500;
  color: var(--ag-text-muted);
}

.sv-item {
  position: relative;
  display: flex;
  align-items: flex-start;
  gap: 10px;
  padding-left: 8px;
  border-radius: var(--radius-md);
  transition: background var(--transition-fast);
}

.sv-family {
  margin-bottom: 2px;
}

.sv-item-checkbox {
  margin-top: 12px;
}

.sv-item:hover {
  background: var(--ag-hover);
}

.sv-item.checked {
  background: var(--ag-accent-subtle);
}

/* Selected row accent bar */
.sv-item.active {
  background: var(--ag-accent-subtle);
}

.sv-item.active::before {
  content: '';
  position: absolute;
  left: 0;
  top: 8px;
  bottom: 8px;
  width: 3px;
  border-radius: 0 3px 3px 0;
  background: var(--ag-accent);
}

.sv-item-open {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: 3px;
  padding: 9px 10px 9px 0;
  border-radius: var(--radius-md);
  text-align: left;
  cursor: pointer;
}

.sv-item-open:focus-visible {
  outline-offset: -2px;
}

.sv-item-head {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
}

.sv-item-title {
  flex: 1;
  min-width: 0;
  font-size: 13px;
  font-weight: 550;
  line-height: 1.45;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  color: var(--ag-text-strong);
}

.sv-item.active .sv-item-title {
  font-weight: 600;
}

.sv-item.context:not(.active) .sv-item-title {
  color: var(--ag-text-tertiary);
}

.sv-item-time {
  flex-shrink: 0;
  font-size: 10.5px;
  color: var(--ag-text-muted);
  white-space: nowrap;
}

.sv-item-summary {
  font-size: 11.5px;
  line-height: 1.45;
  color: var(--ag-text-tertiary);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.sv-item-sub {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 3px 6px;
  min-width: 0;
  font-size: 11px;
  color: var(--ag-text-tertiary);
  white-space: nowrap;
}

.sv-item-project {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
}

.sv-item-project svg {
  width: 11px;
  height: 11px;
  color: var(--ag-text-muted);
}

/* Subagent families */
.sv-family-toggle {
  display: flex;
  align-items: center;
  gap: 6px;
  width: calc(100% - 34px);
  min-width: 0;
  height: 24px;
  margin: 1px 0 2px 34px;
  padding: 0 8px 0 4px;
  border-radius: var(--radius-sm);
  font-size: 11px;
  color: var(--ag-text-tertiary);
  white-space: nowrap;
  cursor: pointer;
  transition: background var(--transition-fast), color var(--transition-fast);
}

.sv-family-toggle:hover:not(:disabled) {
  background: var(--ag-hover);
  color: var(--ag-text-strong);
}

.sv-family-caret {
  width: 10px;
  height: 10px;
  stroke-width: 1.8 !important;
  transition: transform var(--transition-fast);
}

.sv-family-toggle.open .sv-family-caret {
  transform: rotate(90deg);
}

.sv-family-count {
  font-weight: 600;
}

.sv-family-names {
  display: flex;
  gap: 8px;
  min-width: 0;
  overflow: hidden;
  color: var(--ag-text-muted);
}

.sv-family-name {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
}

.sv-family-checked {
  margin-inline-start: auto;
  padding-left: 6px;
  color: var(--ag-accent);
  font-weight: 600;
}

.sv-children {
  position: relative;
  margin: 0 0 4px 22px;
  padding-left: 6px;
}

/* Rail joining the subagents to their parent */
.sv-children::before {
  content: '';
  position: absolute;
  left: 0;
  top: 0;
  bottom: 14px;
  width: 1.5px;
  border-radius: 1px;
  background: var(--ag-border-hover);
}

.sv-child {
  margin-left: calc(var(--depth, 0) * 14px);
  margin-bottom: 1px;
}

.sv-child::after {
  content: '';
  position: absolute;
  left: calc(-6px - var(--depth, 0) * 14px);
  top: 14px;
  width: calc(6px + var(--depth, 0) * 14px);
  height: 1.5px;
  background: var(--ag-border-hover);
}

.sv-child.active::before {
  display: none;
}

.sv-child.active::after {
  background: var(--ag-accent);
}

.sv-child .sv-item-checkbox {
  margin-top: 6px;
}

.sv-child .sv-item-open {
  padding-block: 5px;
  gap: 2px;
}

.sv-child-title {
  font-size: 12px;
  font-weight: 450;
  color: var(--ag-text-secondary);
}

.sv-child.active .sv-child-title {
  color: var(--ag-text-strong);
}

@container (max-width: 290px) {
  .sv-child .sv-item-head {
    flex-wrap: wrap;
    justify-content: space-between;
    row-gap: 2px;
  }
  .sv-child-title { order: 1; flex-basis: 100%; }
}

/* Agent tags and tones */
.sv-agent-tag {
  flex-shrink: 1;
  min-width: 0;
  max-width: 60%;
  padding: 0 6px;
  border-radius: 5px;
  font-size: 10.5px;
  font-weight: 600;
  line-height: 17px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  background: var(--tone-subtle);
  color: var(--tone);
}

.sv-agent-tag.standalone {
  background: transparent;
  box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--tone) 45%, transparent);
}

.sv-agent-dot {
  width: 6px;
  height: 6px;
  flex-shrink: 0;
  border-radius: 50%;
  background: var(--tone);
}

.sv-tone-0 { --tone: var(--ag-accent); --tone-subtle: var(--ag-accent-subtle); }
.sv-tone-1 { --tone: var(--ag-rust); --tone-subtle: var(--ag-rust-subtle); }
.sv-tone-2 { --tone: var(--ag-bronze); --tone-subtle: var(--ag-bronze-subtle); }
.sv-tone-3 { --tone: var(--ag-plum); --tone-subtle: var(--ag-plum-subtle); }

.sv-index-only {
  padding: 0 6px;
  border-radius: var(--radius-pill);
  background: var(--ag-warning-subtle);
  color: var(--ag-warning);
  font-weight: 500;
}

.sv-provider-badge {
  padding: 0 6px;
  border-radius: 5px;
  font-size: 10px;
  font-weight: 650;
  line-height: 17px;
  letter-spacing: 0.02em;
  white-space: nowrap;
  flex-shrink: 0;
}

.sv-provider-antigravity, .sv-provider-t3code { background: var(--ag-accent-subtle); color: var(--ag-accent); }
.sv-provider-agy, .sv-provider-magpie { background: var(--ag-bronze-subtle); color: var(--ag-bronze); }
.sv-provider-vscode { background: var(--ag-success-subtle); color: var(--ag-success); }
.sv-provider-unknown { background: var(--ag-surface-2); color: var(--ag-text-secondary); }

.sv-batch-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  flex-wrap: wrap;
  gap: 6px 8px;
  margin: 0 8px 8px;
  padding: 8px 8px 8px 12px;
  border-radius: var(--radius-md);
  background: var(--ag-surface-2);
  flex-shrink: 0;
}

.sv-batch-count {
  margin-inline-end: auto;
  font-size: 12px;
  font-weight: 600;
  color: var(--ag-text-strong);
}

.sv-batch-bar .sv-export-btn,
.sv-batch-bar .sv-danger-btn {
  padding-inline: 9px;
}

.sv-slide-enter-active,
.sv-slide-leave-active {
  transition: opacity var(--transition-fast), transform var(--transition-fast);
}

.sv-slide-enter-from,
.sv-slide-leave-to {
  opacity: 0;
  transform: translateY(6px);
}

/* Buttons */
.sv-export-btn,
.sv-danger-btn {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  height: 28px;
  padding: 0 12px;
  border-radius: var(--radius-pill);
  font-size: 12px;
  font-weight: 500;
  white-space: nowrap;
  cursor: pointer;
  transition: background var(--transition-fast), color var(--transition-fast);
}

.sv-danger-btn svg {
  width: 13px;
  height: 13px;
}

.sv-danger-btn {
  box-shadow: inset 0 0 0 1px var(--ag-error-border);
  color: var(--ag-error);
}

.sv-danger-btn:hover:not(:disabled) {
  background: var(--ag-error-subtle);
}

.sv-danger-btn.solid {
  background: var(--ag-error-solid);
  box-shadow: none;
  color: #fff;
}

.sv-danger-btn.solid:hover:not(:disabled) {
  background: var(--ag-error-solid);
  filter: brightness(1.1);
}

.sv-icon-btn {
  display: grid;
  place-items: center;
  width: 22px;
  height: 22px;
  border-radius: 6px;
  color: var(--ag-text-muted);
  cursor: pointer;
  flex-shrink: 0;
}

.sv-icon-btn svg {
  width: 13px;
  height: 13px;
}

.sv-icon-btn:hover {
  background: var(--ag-hover);
  color: var(--ag-text-strong);
}

/* Session detail */
.sv-msg-pane {
  flex: 1;
  container-type: inline-size;
}

/* Icon-only actions leave the title a full row in a narrow pane */
@container (max-width: 480px) {
  .sv-session-actions .sv-btn-label { display: none; }
  .sv-session-actions .sv-export-btn,
  .sv-session-actions .sv-danger-btn { padding: 0 9px; }
}

/* Keep room for the transcript in short windows */
@media (max-height: 600px) {
  .sv-msg-header {
    max-height: 50%;
    overflow-y: auto;
  }
}

.sv-empty-msg {
  flex: 1;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 10px;
  padding: 16px 24px;
  text-align: center;
  overflow-wrap: anywhere;
  color: var(--ag-text-muted);
  font-size: 13px;
}

.sv-panel .sv-empty-icon {
  width: 60px;
  height: 52px;
  stroke-width: 1.8;
  color: var(--ag-accent);
  opacity: 0.75;
}

.sv-empty-icon path:first-child { fill: var(--ag-accent-subtle); stroke: var(--ag-text-muted); }
.sv-empty-icon path:nth-child(2) { fill: var(--ag-surface); }
.sv-empty-msg:has(.sv-empty-icon) { color: var(--ag-text-tertiary); }

.sv-error-text {
  color: var(--ag-error);
}

.sv-msg-header {
  display: flex;
  flex-direction: column;
  gap: 7px;
  padding: 14px 18px 12px 22px;
  border-bottom: 1px solid var(--ag-border);
  flex-shrink: 0;
}

.sv-crumbs {
  display: flex;
  align-items: center;
  gap: 6px;
  min-width: 0;
  font-size: 11.5px;
  color: var(--ag-text-tertiary);
}

.sv-crumb {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  min-width: 0;
  max-width: 55%;
  height: 22px;
  padding: 0 8px 0 6px;
  border-radius: var(--radius-pill);
  background: var(--ag-hover);
  color: var(--ag-text-secondary);
  white-space: nowrap;
  cursor: pointer;
  transition: background var(--transition-fast), color var(--transition-fast);
}

.sv-crumb.static {
  cursor: default;
}

.sv-crumb.sv-fork-source {
  max-width: none;
}

.sv-crumb svg {
  width: 12px;
  height: 12px;
}

button.sv-crumb:hover:not(:disabled) {
  background: var(--ag-accent-subtle);
  color: var(--ag-text-strong);
}

.sv-crumb-label {
  flex-shrink: 0;
  color: var(--ag-text-muted);
}

.sv-crumb-name {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
}

.sv-crumb-name.mono {
  font-family: var(--ag-font-mono);
  font-size: 10.5px;
}

.sv-crumb-sep {
  width: 10px;
  height: 10px;
  color: var(--ag-text-muted);
}

.sv-crumbs .sv-agent-tag {
  max-width: 40%;
}

.sv-crumb-hint {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 11px;
  color: var(--ag-text-muted);
}

.sv-agent-strip {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 5px 6px;
  max-height: 58px;
  overflow-y: auto;
}

.sv-agent-strip-label {
  margin-inline-end: 2px;
  font-size: 11.5px;
  font-weight: 600;
  color: var(--ag-text-tertiary);
}

.sv-agent-chip {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  max-width: 220px;
  height: 22px;
  padding: 0 9px 0 8px;
  border-radius: var(--radius-pill);
  background: var(--ag-surface-2);
  box-shadow: inset 0 0 0 1px var(--ag-border);
  font-size: 11.5px;
  color: var(--ag-text-secondary);
  white-space: nowrap;
  cursor: pointer;
  transition: background var(--transition-fast), color var(--transition-fast);
}

.sv-agent-chip:hover:not(:disabled) {
  background: var(--ag-accent-subtle);
  color: var(--ag-text-strong);
}

.sv-agent-chip-name {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
}

.sv-agent-chip-time {
  flex-shrink: 0;
  font-size: 10.5px;
  color: var(--ag-text-muted);
}

@container (max-width: 520px) {
  .sv-crumb-hint { display: none; }
}

.sv-msg-title-row {
  display: flex;
  align-items: flex-start;
  flex-wrap: wrap;
  gap: 6px 12px;
}

.sv-msg-session-title {
  flex: 1 1 12ch;
  min-width: 0;
  padding-top: 2px;
  overflow-wrap: anywhere;
  font-size: 15px;
  font-weight: 650;
  line-height: 1.4;
  color: var(--ag-text-strong);
}

.sv-session-actions {
  display: flex;
  align-items: center;
  gap: 8px;
  margin-inline-start: auto;
}

.sv-export-btn {
  position: relative;
  box-shadow: inset 0 0 0 1px var(--ag-border-hover);
  color: var(--ag-accent);
}

.sv-export-result {
  user-select: text;
  font-size: 12px;
  color: var(--ag-text-secondary);
  overflow-wrap: anywhere;
}

.sv-msg-meta {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 6px 12px;
}

.sv-meta-item {
  font-size: 12px;
  color: var(--ag-text-tertiary);
}

.sv-path-chip {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  max-width: 220px;
  height: 20px;
  padding: 0 7px;
  border-radius: 6px;
  background: var(--ag-code-bg);
  box-shadow: inset 0 0 0 1px var(--ag-border);
  font-family: var(--ag-font-mono);
  font-size: 11.5px;
  color: var(--ag-text-secondary);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  cursor: pointer;
}

.sv-path-chip svg {
  width: 12px;
  height: 12px;
  color: var(--ag-text-muted);
}

.sv-path-chip:hover {
  background: var(--ag-accent-subtle);
  color: var(--ag-text-strong);
}

.sv-msg-ids {
  display: flex;
  align-items: center;
  gap: 4px 12px;
  min-width: 0;
  font-family: var(--ag-font-mono);
  font-size: 10.5px;
  color: var(--ag-text-muted);
}

.sv-session-id {
  user-select: text;
  white-space: nowrap;
  flex-shrink: 0;
}

.sv-source-path {
  flex: 1;
  min-width: 0;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  user-select: text;
}

@container (max-width: 800px) {
  .sv-tab { padding-inline: 9px; gap: 5px; }
  .sv-search { width: 176px; }
}

@container (max-width: 740px) {
  .sv-tabs:has(.sv-tab:nth-child(6)) .sv-tab-version { display: none; }
}

@container (max-width: 660px) {
  .sv-tab { padding-inline: 8px; gap: 4px; }
  .sv-tab-version { display: none; }
}

@container (max-width: 480px) {
  .sv-msg-ids { flex-wrap: wrap; gap: 2px 8px; }
  .sv-session-id { flex-basis: 100%; white-space: normal; overflow-wrap: anywhere; }
  .sv-msg-header { padding: 10px 14px; gap: 4px; }
  .sv-msg-meta { gap: 4px 8px; }
  .sv-meta-item { font-size: 11px; }
}

@media (max-width: 620px) {
  .sv-header-tools { flex-wrap: wrap; }

  .sv-body {
    flex-direction: column;
    overflow-y: auto;
  }

  .sv-list-pane {
    flex: 1 0 200px;
    width: 100%;
    max-width: none;
  }

  .sv-msg-pane {
    flex: 1 0 260px;
  }
}
</style>
