<template>
  <main ref="pageRef" class="harnessPage" :class="{ standalone: isStandaloneApp }" data-density="dense">
    <div v-if="hasInsetTitlebar && pageVisible" class="windowDragRegion harnessDragRegion electrobun-webkit-app-region-drag" :class="{ aboveDrawer: effectiveNarrow && (leftDrawerOpen || rightDrawerOpen) }" aria-hidden="true" />

    <!-- 三栏工作区（已打开工程或新手引导预览） -->
    <div
      v-if="hasWorkspace"
      ref="workspaceRef"
      class="harnessWorkspace"
      :class="{
        narrow: effectiveNarrow,
        standalone: isStandaloneApp,
        swapped: centerRightSwapped,
        maximized: !effectiveNarrow && inspectorMaximized,
        chatDrawerOpen: !effectiveNarrow && inspectorMaximized && maximizedChatOpen,
        isResizing: resizingSide !== null,
      }">
      <!-- 左右侧边栏缩放展开按钮与右栏放大按钮：始终固定在工作区最左侧 / 最右侧，不随侧栏收放或中右互换位移 -->
      <button
        type="button"
        class="workspaceSidebarToggle left electrobun-webkit-app-region-no-drag"
        :aria-expanded="leftSidebarOpen"
        :aria-label="leftToggleLabel"
        :title="leftToggleTitle"
        @click="toggleLeftSidebar">
        <icon-layout-sidebar :size="16" aria-hidden="true" />
        <span v-if="!leftSidebarOpen && hasListedUnread" class="sidebarUnreadDot" aria-hidden="true" />
      </button>
      <button
        v-if="!effectiveNarrow"
        type="button"
        class="workspaceSidebarToggle maximize electrobun-webkit-app-region-no-drag"
        :class="{ active: inspectorMaximized }"
        :aria-pressed="inspectorMaximized"
        :aria-label="inspectorMaximized ? '还原三栏视图' : '放大右栏'"
        :title="maximizeToggleTitle"
        @click="toggleInspectorMaximize">
        <icon-arrows-minimize v-if="inspectorMaximized" :size="16" aria-hidden="true" />
        <icon-arrows-maximize v-else :size="16" aria-hidden="true" />
      </button>
      <button
        type="button"
        class="workspaceSidebarToggle right electrobun-webkit-app-region-no-drag"
        :aria-expanded="rightSidebarOpen"
        :aria-label="rightSidebarOpen ? '收起右栏' : '展开右栏'"
        :title="rightToggleTitle"
        @click="toggleRightSidebar">
        <icon-layout-sidebar-right :size="16" aria-hidden="true" />
      </button>

      <!-- 桌面停靠左栏 / 窄屏左侧抽屉 -->
      <template v-if="!effectiveNarrow">
        <div
          ref="leftDockRef"
          class="leftDockWrap"
          :class="{ isCollapsed: leftDockHidden }"
          :style="leftDockStyle"
          :inert="leftDockHidden || undefined"
          :aria-hidden="leftDockHidden || undefined">
          <div class="dockInner" :style="leftDockInnerStyle">
            <harnessLeftRail
              :isGuidePreview="isGuidePreview && !currentDirectory"
              :currentDirectory="displayDirectory"
              :projects="projectGroups"
              :expandedProjects="expandedProjects"
              :pinnedProjects="pinnedProjects"
              :pinnedSessions="pinnedSessions"
              :sessionsByDirectory="displaySessionsByDirectory"
              :loadingDirectories="loadingDirectories"
              :failedDirectories="failedDirectories"
              :hasMoreDirectories="hasMoreSessionsByDirectory"
              :loadingMoreDirectories="loadingMoreSessionsByDirectory"
              :canRemoveProject="Boolean(workspaceStore.removeProject)"
              :canEditProject="Boolean(workspaceStore.prepareProjectUpdate)"
              :worktreeProjects="worktreeRail"
              :switchingDirectory="switchingDirectory"
              :pickingDirectory="pickingDirectory"
              :history="displayHistory"
              :activeSessionFile="displaySessionFile"
              :parentFile="railParent"
              :subAgents="railChildren"
              :sessionRunning="sessionRunning"
              :sessionUnread="sessionUnread"
              :canRenameSession="canRenameSession"
              :loadingSessions="agentState.loading || agentState.historyLoading"
              :initialized="agentState.initialized"
              reserveLeft
              @openSearch="openSearchModal"
              @openSettings="settingsVisible = true"
              @pickDirectory="pickProjectDirectory"
              @selectProject="selectProjectDirectory"
              @editProject="editProject"
              @removeProject="onRemoveProject"
              @archiveProject="onArchiveProject"
              @reorderProject="onReorderProject"
              @toggleProjectFold="toggleProjectFold"
              @togglePinProject="onTogglePinProject"
              @togglePinSession="onTogglePinSession"
              @newChat="onNewChat"
              @newChatInProject="onNewChatInProject"
              @refreshSessions="onRefreshSessions"
              @reloadProjectSessions="loadProjectSessions"
              @selectSession="onSelectSession"
              @selectProjectSession="onSelectProjectSession"
              @expandProjectMore="onExpandProjectMore"
              @renameProjectSession="onRenameProjectSession"
              @archiveProjectSession="onArchiveProjectSession"
              @removeProjectSession="onRemoveProjectSession"
              @openSessionTerminal="onOpenSessionTerminal"
              @closeSessionTerminal="onCloseSessionTerminal" />
          </div>
        </div>
        <div
          class="columnResizer left"
          :class="{ active: resizingSide === 'left', isCollapsed: leftDockHidden }"
          role="separator"
          aria-orientation="vertical"
          aria-label="调整左侧工程与会话栏宽度（双击恢复默认）"
          :aria-valuemin="minLeftWidth"
          :aria-valuemax="maxLeftWidth"
          :aria-valuenow="effectiveColumnWidths.left"
          :aria-hidden="leftDockHidden || undefined"
          :tabindex="leftDockHidden ? -1 : 0"
          title="拖拽调整左栏宽度，双击恢复默认"
          @pointerdown="onResizerPointerDown('left', $event)"
          @pointermove="onResizerPointerMove"
          @pointerup="finishResize"
          @pointercancel="finishResize"
          @lostpointercapture="finishResize()"
          @dblclick="resetColumnWidth('left')"
          @keydown="onResizerKeydown('left', $event)" />
      </template>
      <template v-else>
        <transition name="harnessDrawerLeft">
          <div
            v-if="leftDrawerOpen"
            class="drawerBackdrop left"
            role="presentation"
            @click.self="leftDrawerOpen = false">
            <div class="drawerSheet left" role="dialog" aria-label="工程与会话导航抽屉">
              <harnessLeftRail
                :isGuidePreview="isGuidePreview && !currentDirectory"
                :currentDirectory="displayDirectory"
                :projects="projectGroups"
                :expandedProjects="expandedProjects"
                :pinnedProjects="pinnedProjects"
                :pinnedSessions="pinnedSessions"
                :sessionsByDirectory="displaySessionsByDirectory"
                :loadingDirectories="loadingDirectories"
                :failedDirectories="failedDirectories"
                :hasMoreDirectories="hasMoreSessionsByDirectory"
                :loadingMoreDirectories="loadingMoreSessionsByDirectory"
                :canRemoveProject="Boolean(workspaceStore.removeProject)"
                :canEditProject="Boolean(workspaceStore.prepareProjectUpdate)"
                :worktreeProjects="worktreeRail"
                :switchingDirectory="switchingDirectory"
                :pickingDirectory="pickingDirectory"
                :history="displayHistory"
                :activeSessionFile="displaySessionFile"
                :parentFile="railParent"
                :subAgents="railChildren"
                :sessionRunning="sessionRunning"
                :sessionUnread="sessionUnread"
                :canRenameSession="canRenameSession"
                :loadingSessions="agentState.loading || agentState.historyLoading"
                :initialized="agentState.initialized"
                showCollapseButton
                @collapse="leftDrawerOpen = false"
                @openSearch="() => { leftDrawerOpen = false; openSearchModal(); }"
                @openSettings="() => { leftDrawerOpen = false; settingsVisible = true; }"
                @pickDirectory="pickProjectDirectory"
                @selectProject="onSelectProjectFromDrawer"
                @editProject="editProject"
                @removeProject="onRemoveProject"
                @archiveProject="onArchiveProject"
                @reorderProject="onReorderProject"
                @toggleProjectFold="toggleProjectFold"
                @togglePinProject="onTogglePinProject"
                @togglePinSession="onTogglePinSession"
                @newChat="onNewChatFromDrawer"
                @newChatInProject="onNewChatInProjectFromDrawer"
                @refreshSessions="onRefreshSessions"
                @reloadProjectSessions="loadProjectSessions"
                @selectSession="onSelectSessionFromDrawer"
                @selectProjectSession="onSelectProjectSessionFromDrawer"
                @expandProjectMore="onExpandProjectMore"
                @renameProjectSession="onRenameProjectSession"
                @archiveProjectSession="onArchiveProjectSession"
                @removeProjectSession="onRemoveProjectSession"
                @openSessionTerminal="onOpenSessionTerminalFromDrawer"
                @closeSessionTerminal="onCloseSessionTerminal" />
            </div>
          </div>
        </transition>
      </template>

      <!-- 中栏与右栏共用一个底板：中栏直接铺在共用底板上，右栏自带圆角分割底板并带轻微明度区隔 -->
      <div class="workspacePlate">
        <!-- 中栏：Harness 核心编程对话舞台（可与右侧检视栏互换，放大态可作为保活抽屉滑出） -->
        <section
          ref="centerDockRef"
          class="centerDockWrap"
          :class="{ dockedRight: !effectiveNarrow && centerRightSwapped && !rightCollapsed && !inspectorMaximized }"
          :style="centerDockStyle"
          :inert="centerDockHidden || undefined"
          :aria-hidden="centerDockHidden || undefined">
        <div class="centerDockInner">
          <header
            class="stageTopBar electrobun-webkit-app-region-drag"
            :class="{ reserveLeft: stageReserveLeft, reserveRight: stageReserveRight }">
            <div class="barLeft" :class="{ titled: Boolean(displaySessionName) }">
              <button
                v-if="railParent"
                type="button"
                class="barIconBtn"
                :aria-label="viewedParent ? '返回父 Agent' : '返回主会话'"
                :title="viewedParent ? '返回父 Agent' : '返回主会话'"
                @click="backToParent">
                <icon-arrow-left :size="16" aria-hidden="true" />
              </button>
              <span
                v-if="!leftSidebarOpen && displayProjectName"
                class="stageProjectPill"
                :title="displayDirectory">
                <icon-folder :size="13" aria-hidden="true" />
                <span>{{ displayProjectName }}</span>
              </span>
              <!-- 关联了远端的工程：只留云图标与状态点，主机、远端路径与同步状态在悬停提示里 -->
              <span
                v-if="currentMirror"
                class="mirrorTag compact"
                role="img"
                :aria-label="currentMirrorTitle"
                :title="currentMirrorTitle">
                <icon-cloud :size="13" aria-hidden="true" />
                <span class="mirrorDot" :data-tone="toneOf(currentDirectory)" aria-hidden="true" />
              </span>
              <!-- 本机内核的会话在审阅前不能发消息（externalKernelDesign §4.3），顶栏给出个数与审阅入口 -->
              <popoverPanel
                v-if="!isGuidePreview && currentDirectory && isAcpKernel(activeKernel) && mirrorPendingCount > 0"
                v-model:visible="mirrorReviewPopoverOpen"
                class="mirrorReviewTrigger electrobun-webkit-app-region-no-drag"
                trigger="click"
                placement="bottom-start"
                :offset="6"
                :width="320"
                panelLabel="待审远端改动提醒">
                <template #reference>
                  <button
                    type="button"
                    class="mirrorReviewPill electrobun-webkit-app-region-no-drag"
                    :aria-label="`有 ${mirrorPendingCount} 项远端改动待审阅，审阅前不能给 ${activeAcpLabel} 发消息`"
                    :title="`有 ${mirrorPendingCount} 项远端改动待审阅，审阅前不能给 ${activeAcpLabel} 发消息`">
                    <icon-alert-triangle :size="12" aria-hidden="true" />
                    <span class="mirrorReviewLabel">待审</span>
                    <span class="tabularNums">{{ mirrorPendingCount }}</span>
                  </button>
                </template>
                <div class="mirrorReviewPopover">
                  <div class="mirrorReviewHead">
                    <icon-alert-triangle class="mirrorReviewIcon" :size="15" aria-hidden="true" />
                    <span>待审远端改动</span>
                    <span class="mirrorReviewCount tabularNums">{{ mirrorPendingCount }} 项</span>
                  </div>
                  <p class="mirrorReviewDesc">
                    远端改了可执行配置或 Agent 指令文件，{{ activeAcpLabel }} 会直接读取和运行它们。审阅前不能发消息，联调来信也会等着。
                  </p>
                  <div class="mirrorReviewActions">
                    <actionButton variant="ink" size="small" @click="openMirrorReview()">前往审阅</actionButton>
                    <actionButton variant="ghost" size="small" @click="mirrorReviewPopoverOpen = false">知道了</actionButton>
                  </div>
                </div>
              </popoverPanel>
              <textInput
                v-if="editingTitle"
                ref="titleInputRef"
                v-model="titleDraft"
                class="stageTitleInput"
                size="small"
                :maxlength="80"
                aria-label="对话名称"
                @keydown.enter="commitTitleEdit"
                @keydown.esc.prevent="editingTitle = false"
                @blur="commitTitleEdit" />
              <span
                v-else
                class="stageTitle electrobun-webkit-app-region-no-drag"
                :class="{ editable: titleEditable }"
                :title="displaySessionName"
                :tabindex="titleEditable ? 0 : -1"
                @dblclick="startTitleEdit"
                @keydown.enter.prevent="startTitleEdit">
                {{ displaySessionName || "新对话" }}
              </span>
            </div>

            <div class="barRight">
              <popoverPanel
                v-if="viewedSubAgents.length"
                v-model:visible="subAgentsVisible"
                trigger="click"
                placement="bottom-end"
                :width="320"
                panelLabel="子 Agent">
                <template #reference>
                  <button
                    type="button"
                    class="barPillBtn"
                    :aria-label="`子 Agent，共 ${viewedSubAgents.length} 个`"
                    title="子 Agent">
                    <icon-users-group :size="14" aria-hidden="true" />
                    <span class="tabularNums">{{ viewedSubAgents.length }}</span>
                  </button>
                </template>
                <ul class="subAgentPopList">
                  <li v-for="sub in viewedSubAgents" :key="sub.file">
                    <button
                      type="button"
                      class="subAgentPopItem"
                      :class="{ selected: sub.file === agentState.sessionFile }"
                      :data-status="sub.status"
                      :aria-current="sub.file === agentState.sessionFile || undefined"
                      :aria-label="`${sub.name}，${subAgentMarks[sub.status].label}`"
                      :title="`${sub.name} · ${subAgentMarks[sub.status].label}`"
                      @click="selectSubAgentFromPopover(sub.file)">
                      <span class="subPopMark" aria-hidden="true">
                        <component :is="subAgentMarks[sub.status].icon" v-if="subAgentMarks[sub.status].icon" :size="13" />
                        <span v-else class="subPopPulse" />
                      </span>
                      <span class="subPopName">{{ sub.name }}</span>
                      <icon-git-fork v-if="sub.context === 'fork'" class="subPopFork" :size="13" :title="forkSourceTitle(sub)" />
                      <span v-if="sub.result || sub.task" class="subPopSummary">{{ sub.result || sub.task }}</span>
                    </button>
                  </li>
                </ul>
              </popoverPanel>

              <button
                v-if="reconnectTarget"
                type="button"
                class="reconnectCapsule"
                :aria-label="`连接 ${reconnectTarget.hostAlias}`"
                :title="`${reconnectTarget.hostAlias} 未连接，连上后才能同步和联调；点击连接`"
                @click="reconnectMirror(reconnectTarget.binding.hostId)">
                <icon-plug-connected :size="13" aria-hidden="true" />
                <!-- 主机名已在左侧的云图标提示里，这里不再重复，免得顶栏变窄时挤到左侧上面 -->
                <span class="reconnectLabel">连接主机</span>
              </button>
              <!-- 与「连接主机」同一处：主机连上后才出现，文字变长只占标题的位置，不推动右边的按钮 -->
              <linkButton v-if="linkMirror" stage :status="linkMirror" :terminal="stageTerminal" />

              <!-- 内核切换条与分支选择器保持同等胶囊尺度（harnessTermViewDesign §6.1）；顶栏不足 480px 时换成下面的 kernelFold -->
              <div
                v-if="kernelSwitchShown"
                ref="kernelSwitchRef"
                class="kernelSwitcher"
                :class="{ ready: kernelThumbReady }"
                role="group"
                aria-label="选择会话内核">
                <span
                  v-if="kernelThumbReady"
                  class="kernelSwitchThumb"
                  :style="kernelThumbStyle"
                  aria-hidden="true" />
                <button
                  v-for="kernel in kernelChoices"
                  :key="kernel.family"
                  type="button"
                  class="kernelSwitchBtn"
                  :class="{ active: kernel.active }"
                  :aria-pressed="kernel.active"
                  :aria-label="updatePending(kernel.target) ? kernel.label + '，有更新' : kernel.label"
                  :title="kernelSwitchTitle(kernel.target)"
                  @click="selectKernel(kernel.target)">
                  <span class="kernelMark" aria-hidden="true">
                    <icon-plug-connected v-if="isGenericAcpVendor(kernel.family)" class="kernelLogo" :size="17" aria-hidden="true" />
                    <launchIcon v-else :launch="kernel.family" class="kernelLogo" />
                    <span v-if="kernel.warning" class="kernelWarnDot" :title="kernel.warning" />
                    <span v-else-if="updatePending(kernel.target)" class="kernelWarnDot kernelUpdateDot" title="本机内核有更新" />
                  </span>
                </button>
                <button
                  v-if="hostCapabilities.kernelManage"
                  type="button"
                  class="kernelSwitchBtn"
                  aria-label="管理本机内核"
                  title="管理本机内核"
                  @click="openSettingsPanel('kernels')">
                  <icon-plus :size="14" aria-hidden="true" />
                </button>
              </div>
              <!-- 只留当前内核，点开再选，把位置让给会话标题 -->
              <div v-if="kernelSwitchShown" class="kernelFold">
                <dropdownMenu ref="kernelMenuRef" placement="bottom-end" menuLabel="选择会话内核" @command="onKernelMenu">
                  <button
                    type="button"
                    class="barPillBtn"
                    :aria-label="currentKernel ? `会话内核：${currentKernel.label}` : undefined"
                    :title="currentKernel ? kernelSwitchTitle(currentKernel.target) : '用选中的内核开新对话'">
                    <span v-if="currentKernel" class="kernelMark" aria-hidden="true">
                      <icon-plug-connected v-if="isGenericAcpVendor(currentKernel.family)" class="kernelLogo" :size="17" aria-hidden="true" />
                      <launchIcon v-else :launch="currentKernel.family" class="kernelLogo" />
                      <span v-if="currentKernel.warning" class="kernelWarnDot" :title="currentKernel.warning" />
                    <span v-else-if="updatePending(currentKernel.target)" class="kernelWarnDot kernelUpdateDot" title="本机内核有更新" />
                    </span>
                    <template v-else>选择内核</template>
                    <icon-chevron-down class="kernelFoldCaret" :size="12" aria-hidden="true" />
                  </button>
                  <template #dropdown>
                    <dropdownItem
                      v-for="kernel in kernelChoices"
                      :key="kernel.family"
                      :command="kernel.target"
                      :selected="kernel.active"
                      :title="kernelSwitchTitle(kernel.target)">
                      <span class="kernelMark" aria-hidden="true">
                        <icon-plug-connected v-if="isGenericAcpVendor(kernel.family)" class="kernelLogo" :size="17" aria-hidden="true" />
                        <launchIcon v-else :launch="kernel.family" class="kernelLogo" />
                        <span v-if="kernel.warning" class="kernelWarnDot" />
                    <span v-else-if="updatePending(kernel.target)" class="kernelWarnDot kernelUpdateDot" title="本机内核有更新" />
                      </span>
                      {{ kernel.label }}
                    </dropdownItem>
                    <dropdownItem v-if="hostCapabilities.kernelManage" command="manage" divided>
                      <icon-plus :size="16" aria-hidden="true" />
                      管理本机内核
                    </dropdownItem>
                  </template>
                </dropdownMenu>
              </div>

              <!-- 外部内核账号额度胶囊（本机 Antigravity / Codex、远程 Antigravity、远程 Claude Code） -->
              <accountQuotaPopover
                v-if="!isGuidePreview && currentDirectory && activeQuotaKernel"
                :kernel="activeQuotaKernel"
                :acpAvailable="activeQuotaAcpAvailable"
                :acpAuthRequired="activeQuotaAcpAuthRequired"
                :acpTier="activeQuotaAcpTier"
                :hostId="activeQuotaHostId"
                :hostAlias="activeQuotaHostAlias"
                :hostConnected="activeQuotaHostConnected"
                :terminalId="activeQuotaTerminalId"
                :activeModel="activeQuotaModel"
                :ccStore="ccStore" />

              <gitBranchPicker
                v-if="gitSummary.isRepo"
                :directory="displayDirectory"
                :branch="gitSummary.branch || 'HEAD'"
                :changedCount="gitSummary.changedCount"
                variant="stage"
                placement="bottom-end"
                showDiffLink
                :isGuidePreview="isGuidePreview && !currentDirectory"
                :beforeCheckout="beforeBranchCheckout"
                @switched="onBranchSwitched"
                @openDiff="openGitInspector" />

              <!-- 远程面快捷切换：未在远程面时一键打开远程面，已在远程面时再点切回本地检视面；右栏收放统一交由最右侧固定按钮 -->
              <button
                v-if="!isGuidePreview"
                type="button"
                class="barIconBtn remoteToggle"
                :class="{ active: remoteFaceOpen }"
                :aria-label="remoteFaceOpen ? '切回本地检视（文件、变更与记忆）' : `远程终端（VPS），已连接 ${remoteSession.connectedCount.value} 台`"
                :aria-pressed="remoteFaceOpen"
                :title="remoteFaceOpen ? '切回本地检视（文件、变更与记忆）' : '远程终端（VPS）'"
                @click="toggleRemoteInspector">
                <icon-server :size="16" aria-hidden="true" />
                <span v-if="remoteSession.connectedCount.value" class="remoteCount" aria-hidden="true">{{ remoteSession.connectedCount.value }}</span>
                <span v-if="overallTone" class="mirrorDot overall" :data-tone="overallTone" aria-hidden="true" />
              </button>
            </div>
          </header>

          <div class="stageMain">
            <div v-if="currentDirectory" ref="piStageRef" class="piStage">
              <!-- 以前的 Coda 会话只能查看（externalKernelDesign §4.1）；视图一直挂着，历史、改名与归档都经它读写 -->
              <div v-show="viewingOld" class="oldSession">
                <agent ref="agentView" v-model="agentVisible" hideMenu @stateChange="onAgentStateChange" />
                <div v-if="viewingOld && agentState.sessionFile && !viewedParent" class="oldSessionBar">
                  <span class="oldSessionNote">以前的 Coda 会话，只能查看</span>
                  <span v-if="continueKernels.length" class="oldSessionActions" role="group" aria-label="换内核继续">
                    <span>换内核继续</span>
                    <actionButton
                      v-for="kernel in continueKernels"
                      :key="kernel.vendor"
                      variant="secondary"
                      size="small"
                      :aria-label="`用 ${kernel.label} 继续`"
                      :title="`用 ${kernel.label} 开新对话，第一条消息附上这段对话的记录`"
                      @click="continueOld(kernel.vendor)">
                      <span class="kernelMark" aria-hidden="true">
                        <icon-plug-connected v-if="isGenericAcpVendor(kernel.vendor)" class="kernelLogo" :size="17" aria-hidden="true" />
                        <launchIcon v-else :launch="kernel.vendor" class="kernelLogo" />
                      </span>
                      {{ kernel.label }}
                    </actionButton>
                  </span>
                  <actionButton v-else variant="secondary" size="small" @click="chooseKernel">选择内核</actionButton>
                </div>
              </div>
              <div v-if="!activeKernel" class="kernelStage">
                <spinnerIcon v-if="probing && !choosing" :size="20" />
                <kernelChooser
                  v-else
                  :families="chooserFamilies"
                  :registered="registeredKernels"
                  :remote="chooserHosts"
                  @pick="pickKernel"
                  @changed="refreshKernels"
                  @connect="openRemoteForCc" />
              </div>
              <acpConversation
                v-if="activeAcpStore"
                :key="activeAcpStore.vendor"
                ref="acpViewRef"
                :directory="currentDirectory"
                :store="activeAcpStore"
                :slashActions="sessionSlashActions"
                :switchable="Boolean(otherLocation)"
                @openSettings="openSettingsPanel"
                @chooseKernel="chooseKernel"
                @switchLocation="switchLocation" />
              <ccConversation
                v-if="isRemoteTuiKernel(activeKernel)"
                ref="ccViewRef"
                :directory="currentDirectory"
                :store="ccStore"
                :key="activeKernel"
                :adapter="remoteAdapter"
                :localAgyAvailable="acpKernelAvailable"
                :switchable="Boolean(otherLocation)"
                @openTerminal="openCcTerminal"
                @openRemote="openRemoteForCc"
                @showRemoteFiles="showRemoteFiles"
                @switchLocation="switchLocation"
                @draftHostChange="ccDraftHostId = $event" />
              <selectionQuoteMenu
                :root="piStageRef"
                :active="stageActive && Boolean(kernelFamily(activeKernel))"
                :contextKey="quoteContextKey"
                @quote="onQuoteReply" />
              <conversationLinks
                v-if="!isGuidePreview"
                :root="piStageRef"
                :active="stageActive"
                :place="linkPlace"
                @openFile="openFileInInspector"
                @showRemoteFiles="showRemoteFiles" />
            </div>

            <!-- 无工程且处于新手引导预览时的中栏只读示例 -->
            <div v-else class="harnessPreviewStage" aria-hidden="true">
              <div class="previewTimelineRail">
                <div class="previewStep">
                  <span class="stepDot" />
                  <span>读取 <code>routes/mod.rs</code></span>
                  <em>0.08s</em>
                </div>
                <div class="previewStep">
                  <span class="stepDot" />
                  <span>编辑 <code>routes/fetchModels.rs</code>（+38 / -6）</span>
                  <em>0.24s</em>
                </div>
                <div class="previewStep">
                  <span class="stepDot okDot" />
                  <span>执行 <code>cargo check --locked -p coda-runtime</code></span>
                  <em>1.82s</em>
                </div>
              </div>

              <div class="previewDiffCard">
                <div class="previewDiffHead">
                  <span>crates/codaRuntime/src/routes/fetchModels.rs</span>
                  <span class="diffStat"><em class="addCount">+38</em> <em class="delCount">-6</em></span>
                </div>
                <div class="previewDiffBody">
                  <div class="diffLine"><span>42</span><code>let inferred = compat::resolve(id);</code></div>
                  <div class="diffLine delLine"><span>43</span><code>- out.push(json!({ "id": id }));</code></div>
                  <div class="diffLine addLine"><span>43</span><code>+ if let Some(cw) = compat::contextWindow(entry) {</code></div>
                  <div class="diffLine addLine"><span>44</span><code>+   model.insert("contextWindow".into(), json!(cw));</code></div>
                  <div class="diffLine addLine"><span>45</span><code>+ }</code></div>
                </div>
              </div>

              <div class="previewTerminal">
                <div class="termCmd"><code>$ cargo check --locked -p coda-runtime</code></div>
                <div class="termPass">Finished `dev` profile in 1.82s · exit code 0</div>
              </div>
            </div>
          </div>
        </div>
        </section>

        <!-- 桌面停靠右栏（位于共用底板内，自带圆角分割底板；跨 1100px 断点与窄屏抽屉共保活同一检视实例） -->
        <div
          v-show="!effectiveNarrow"
          class="columnResizer right"
          :class="{ active: resizingSide === 'right', isCollapsed: rightResizerHidden }"
          role="separator"
          aria-orientation="vertical"
          :aria-label="centerRightSwapped ? '调整右侧对话栏宽度（双击恢复默认）' : '调整右侧检视栏宽度（双击恢复默认）'"
          :aria-valuemin="minRightSlotWidth"
          :aria-valuemax="maxRightWidth"
          :aria-valuenow="effectiveColumnWidths.right"
          :aria-hidden="rightResizerHidden || undefined"
          :tabindex="rightResizerHidden ? -1 : 0"
          :title="centerRightSwapped ? '拖拽调整右侧对话栏宽度，双击恢复默认' : '拖拽调整右栏宽度，双击恢复默认'"
          @pointerdown="onResizerPointerDown('right', $event)"
          @pointermove="onResizerPointerMove"
          @pointerup="finishResize"
          @pointercancel="finishResize"
          @lostpointercapture="finishResize()"
          @dblclick="resetColumnWidth('right')"
          @keydown="onResizerKeydown('right', $event)" />
        <div
          v-show="!effectiveNarrow"
          ref="rightDockRef"
          class="rightDockWrap"
          :class="{ isCollapsed: rightDockHidden }"
          :style="rightDockStyle"
          :inert="rightDockHidden || undefined"
          :aria-hidden="rightDockHidden || undefined">
          <div class="dockInner rightSplitPlate" :style="rightDockInnerStyle">
            <Teleport defer :to="narrowDrawerSlotRef" :disabled="!effectiveNarrow || !narrowDrawerSlotRef">
              <harnessInspectorPanel
                ref="rightInspectorRef"
                v-model:activeTab="inspectorTab"
                v-model:browserSessionId="browserTabSessionId"
                :directory="displayDirectory"
                :browserActive="pageVisible && (effectiveNarrow ? rightDrawerOpen : !rightDockHidden)"
                :browserAttention="browserAttention"
                :browserControl="browserControl"
                :browserRunning="browserRunning"
                :canSwap="!effectiveNarrow"
                :swapped="!effectiveNarrow && centerRightSwapped"
                :maximized="!effectiveNarrow && inspectorMaximized"
                :chatDrawerOpen="!effectiveNarrow && maximizedChatOpen"
                :streaming="isAnySessionRunning"
                :reserveLeft="inspectorReserveLeft"
                :reserveRight="inspectorReserveRight"
                :isGuidePreview="isGuidePreview && !currentDirectory"
                :closable="effectiveNarrow"
                :drawerMaximized="rightDrawerMaximized"
                :maximizeTitle="maximizeToggleTitle"
                :panelOpen="rightSidebarOpen"
                :beforeCheckout="beforeBranchCheckout"
                :beforeDiscard="beforeGitDiscard"
                :windowDrag="!effectiveNarrow"
                @collapse="collapseRight"
                @toggleSwap="toggleCenterRightSwap"
                @toggleMaximize="toggleInspectorMaximize"
                @toggleChatDrawer="maximizedChatOpen = !maximizedChatOpen"
                @gitSummary="onGitSummary"
                @quote="onInspectorQuote" />
            </Teleport>
          </div>
        </div>
      </div>

      <!-- 窄屏右侧抽屉（常驻挂载以保留 Teleport 目标节点，收起时不卸载面板） -->
      <transition name="harnessDrawerRight">
        <div
          v-show="effectiveNarrow && rightDrawerOpen"
          class="drawerBackdrop right"
          role="presentation"
          @click.self="void closeRightDrawer()">
          <div ref="narrowDrawerSlotRef" class="drawerSheet right" :class="{ maximized: rightDrawerMaximized }" role="dialog" aria-label="代码文件与变更检视抽屉" />
        </div>
      </transition>
    </div>

    <!-- 空态：尚未打开任何工程文件夹。左侧是顶栏 + 居中引导，右侧是与工作区右栏同形制的远程侧边栏卡片（同一套外边距） -->
    <div v-else class="piEmptyShell">
      <div class="emptyMain">
        <header class="emptyHeader electrobun-webkit-app-region-drag">
          <div class="emptyHeaderLeft">
            <button
              v-if="!isStandaloneApp"
              class="exitHomeButton"
              type="button"
              aria-label="退出 Coda Harness"
              title="退出 Coda Harness"
              @click="exitPage">
              <icon-arrow-left :size="14" aria-hidden="true" />
              <span>退出 Harness</span>
            </button>
            <div v-else class="standaloneBrand">
              <component :is="harnessMark" v-if="harnessMark" :size="20" />
              <svg v-else class="harnessMarkFallback" style="--markSize: 20px" viewBox="0 0 24 24" aria-hidden="true">
                <g transform="translate(12 12) scale(1.32) translate(-12 -12)">
                  <path class="markInk" d="M7.9 8.95 4.85 12 7.9 15.05 M16.12 8.8 19.32 12 16.12 15.2" />
                  <path class="markSlash" d="M13.28 7 10.72 17" />
                </g>
              </svg>
              <span class="standaloneTitle">Coda Harness</span>
            </div>
          </div>
          <div class="emptyHeaderRight">
            <button
              class="iconActionButton remoteToggle"
              :class="{ active: emptyRemoteOpen }"
              type="button"
              :aria-label="`远程终端（VPS），已连接 ${remoteSession.connectedCount.value} 台`"
              :aria-pressed="emptyRemoteOpen"
              title="远程终端（VPS）"
              @click="toggleEmptyRemote">
              <icon-server :size="16" aria-hidden="true" />
              <span v-if="remoteSession.connectedCount.value" class="remoteCount" aria-hidden="true">{{ remoteSession.connectedCount.value }}</span>
              <span v-if="overallTone" class="mirrorDot overall" :data-tone="overallTone" aria-hidden="true" />
            </button>
            <button
              class="iconActionButton"
              type="button"
              :disabled="pickingDirectory"
              aria-label="打开项目文件夹"
              title="打开项目文件夹"
              @click="pickProjectDirectory">
              <icon-folder-plus :size="16" aria-hidden="true" />
            </button>
            <button
              class="iconActionButton"
              type="button"
              aria-label="设置"
              title="设置"
              @click="settingsVisible = true">
              <icon-settings :size="16" aria-hidden="true" />
            </button>
          </div>
        </header>

        <div class="piEmpty">
          <div class="emptyColumn">
            <div class="emptyIntro">
              <component :is="harnessMark" v-if="harnessMark" :size="48" />
              <svg v-else class="harnessMarkFallback" style="--markSize: 48px" viewBox="0 0 24 24" aria-hidden="true">
                <g transform="translate(12 12) scale(1.32) translate(-12 -12)">
                  <path class="markInk" d="M7.9 8.95 4.85 12 7.9 15.05 M16.12 8.8 19.32 12 16.12 15.2" />
                  <path class="markSlash" d="M13.28 7 10.72 17" />
                </g>
              </svg>
              <h1 class="emptyTitle">Coda Harness</h1>
              <p class="emptySubtitle">打开本地项目文件夹，在三栏编程工作台里对话、审阅 Git Diff 并直接编辑代码</p>
            </div>
            <actionButton
              variant="ink"
              size="medium"
              compactTouch
              :loading="pickingDirectory"
              @click="pickProjectDirectory">
              <icon-folder-open v-if="!pickingDirectory" :size="14" aria-hidden="true" />
              <span>打开项目文件夹</span>
            </actionButton>
            <actionButton
              variant="secondary"
              size="medium"
              compactTouch
              @click="openRemoteAdd">
              <icon-server :size="14" aria-hidden="true" />
              <span>连接远程 VPS</span>
            </actionButton>
            <section v-if="projectList.length" class="recentSection" aria-label="最近工程">
              <span class="recentLabel">最近工程</span>
              <div class="recentList" @pointerleave="activeRecentDirectory = null">
                <dropdownMenu
                  v-for="{ primary: item } in projectGroups"
                  :key="item.directory"
                  trigger="contextmenu"
                  placement="bottom-start"
                  menuLabel="项目操作"
                  :disabled="!workspaceStore.prepareProjectUpdate || switchingDirectory"
                  @command="editProject(item.directory)">
                  <button
                    type="button"
                    class="recentItem"
                    :class="{ isActive: activeRecentDirectory === item.directory }"
                    :disabled="switchingDirectory"
                    :title="item.directory"
                    @pointerenter="activeRecentDirectory = item.directory"
                    @focus="activeRecentDirectory = item.directory"
                    @blur="clearActiveRecent(item.directory)"
                    @click="activateDirectory(item.directory)">
                    <span class="recentName">{{ item.name }}</span>
                    <span
                      v-if="mirrorOf(item.directory)"
                      class="mirrorTag"
                      :title="`关联远端 ${mirrorOf(item.directory)?.hostAlias}：${mirrorOf(item.directory)?.binding.remotePath}`">
                      <icon-cloud :size="12" aria-hidden="true" />
                      <span class="mirrorHost">{{ mirrorOf(item.directory)?.hostAlias }}</span>
                      <span class="mirrorDot" :data-tone="toneOf(item.directory)" :title="toneText(item.directory)" aria-hidden="true" />
                    </span>
                    <span class="recentPath" dir="ltr">{{ formatShortPath(item.directory) }}</span>
                  </button>
                  <template #dropdown>
                    <dropdownItem command="editProject" :icon="IconSettings">本地项目设置</dropdownItem>
                  </template>
                </dropdownMenu>
              </div>
            </section>
          </div>
        </div>
      </div>
      <rightSidebar
        v-if="emptyRemoteOpen && !effectiveNarrow"
        v-model:view="emptyRemoteTab"
        windowDrag
        @close="emptyRemoteOpen = false" />
    </div>

    <component
      :is="modalDialog"
      v-if="!hasWorkspace && emptyRemoteOpen && effectiveNarrow"
      :modelValue="true"
      class="workDialog harnessRemoteDialog"
      width="540px"
      alignCenter
      @update:modelValue="(val: boolean) => { if (!val) emptyRemoteOpen = false; }">
      <template #header="{ titleId, titleClass }">
        <span class="dialogBadge" data-tone="info"><icon-server :size="16" aria-hidden="true" /></span>
        <span :id="titleId" :class="titleClass">{{ emptyRemoteTab === "files" ? "远端文件（VPS）" : "远程终端（VPS）" }}</span>
      </template>
      <div class="harnessRemoteDialogBody">
        <rightSidebar v-model:view="emptyRemoteTab" floating />
      </div>
    </component>

    <workspacePicker ref="directoryPickerRef" hideTrigger />
    <localProjectSettings
      v-if="editingProject && pageVisible"
      :original="editingProject"
      :saving="switchingDirectory"
      @close="editingProject = undefined"
      @save="saveProjectSettings" />
    <archiveDialog @archived="onWorktreeArchived" />
    <approvalStack v-if="!isGuidePreview" />
    <harnessSearchModal
      ref="searchModalRef"
      v-model="searchModalVisible"
      :projects="displayProjects"
      :currentDirectory="displayDirectory"
      :sessionsByDirectory="displaySessionsByDirectory"
      :pinnedSessions="pinnedSessions"
      :activeSessionFile="displaySessionFile"
      :isGuidePreview="isGuidePreview && !currentDirectory"
      :actions="availableActions"
      :leftCollapsed="!leftSidebarOpen"
      :rightCollapsed="!rightSidebarOpen"
      :inspectorMaximized="effectiveNarrow ? rightDrawerOpen && rightDrawerMaximized : inspectorMaximized"
      :centerRightSwapped="centerRightSwapped"
      :effectiveNarrow="effectiveNarrow"
      @selectSession="onSelectProjectSession"
      @selectProject="selectProjectDirectory"
      @openFile="openFileInInspector"
      @runCommand="onSearchCommand" />
    <settings v-if="pageVisible" v-model="settingsVisible" :panel="settingsPanel" />
  </main>
</template>

<script setup lang="ts">
import { computed, getCurrentInstance, nextTick, onBeforeUnmount, onMounted, provide, reactive, ref, shallowReactive, toRef, watch, type Component } from "vue";
import { onBeforeRouteLeave, useRoute } from "vue-router";
import { useSessionActions, useSessionPreferences } from "./useSessionActions";
import {
  IconAlertCircle,
  IconAlertTriangle,
  IconArrowLeft,
  IconArrowsMaximize,
  IconArrowsMinimize,
  IconCheck,
  IconChevronDown,
  IconClock,
  IconCloud,
  IconFolder,
  IconFolderOpen,
  IconFolderPlus,
  IconGitFork,
  IconLayoutSidebar,
  IconLayoutSidebarRight,
  IconPlayerStop,
  IconPlugConnected,
  IconPlus,
  IconServer,
  IconSettings,
  IconUsersGroup,
} from "@tabler/icons-vue";
import { acpDirectoryOf, isRemoteTuiKernel, useSessionProjection } from "./useSessionProjection";
import { useRemoteHistory } from "./useRemoteHistory";
import { useHarnessColumns } from "./useHarnessColumns";
import { formatShortPath, projectBaseName } from "./format";
import {
  useHost,
  type AgentHandle,
  type HarnessProject,
  type HarnessProjectSettings,
  type HarnessNewsDraft,
  type HarnessPulseTarget,
  type HarnessQuoteItem,
  type WorkspacePickerHandle,
} from "./host";
import type { AgentSubAgent } from "@coda/contracts/agent/types";
import { findModelOption, parseModelValue } from "@coda/contracts/acpModels";
import { builtinAcpVendors, isGenericAcpVendor, type LocalAcpVendor, type HarnessKernelId } from "@coda/contracts/harnessAcp";
import { kernelLabels, type AcpRegistry, type HarnessKernelFamily } from "@coda/contracts/harnessKernels";
import type { QuotaKernel } from "./quota/quotaFormat";
import type { HarnessCcAdapter, HarnessSyncStatus } from "@coda/contracts/harnessRemote";
import type { AppShortcutId } from "@coda/contracts/appShortcuts";
import acpConversation from "./acp/acpConversation.vue";
import {
  createAcpSessionStore,
  isAcpFileKey,
  isAcpKernel,
  type AcpSessionStore,
} from "./acp/acpSession";
import launchIcon from "./remote/launchIcon.vue";
import ccConversation from "./cc/ccConversation.vue";
import { ccDraftKey, parseTuiFileKey, sessionAdapter, tuiFileKey } from "./cc/ccSession";
import harnessLeftRail from "./leftRail/harnessLeftRail.vue";
import localProjectSettings from "./localProjectSettings.vue";
import harnessSearchModal from "./harnessSearchModal.vue";
import { availableSlashActions, type HarnessCommandId } from "./slashActions";
import { installScrollReveal } from "./scrollReveal";
import rightSidebar from "./remote/rightSidebar.vue";
import { useRemotePanel } from "./useRemotePanel";
import { useSessionTerminals } from "./useSessionTerminals";
import { openTerminalChatKey } from "./remote/remoteSession";
import archiveDialog from "./remote/sync/archiveDialog.vue";
import approvalStack from "./remote/toolkit/approvalStack.vue";
import { normalizePath, pathWithin, samePath } from "./remote/sync/syncFormat";
import { dirsOf } from "./remote/terminalTree";
import { forgetNewAcpDrafts, keepAcpDraft, takeAcpDraft, type AcpDraftTarget } from "./acp/acpDrafts";
import { useProjectNavigation, waitForHistory, type ProjectAction, type ProjectGroup, type NavigationResult } from "./useProjectNavigation";
import { useWorktreeGroups } from "./remote/sync/worktreeGroups";
import linkButton from "./remote/link/linkButton.vue";
import { linkTerminalKey, useLinkStore } from "./remote/link/linkStore";
import harnessInspectorPanel, { type HarnessInspectorTab } from "./rightInspector/harnessInspectorPanel.vue";
import accountQuotaPopover from "./quota/accountQuotaPopover.vue";
import conversationLinks from "./rows/conversationLinks.vue";
import selectionQuoteMenu from "./rows/selectionQuoteMenu.vue";
import { checkingDirectories, sessionKernel, sessionLinksKey, stepSessionKey, useSessionLinks } from "./sessions/sessionLinks";
import gitBranchPicker from "./rightInspector/gitBranchPicker.vue";
import type { GitSummary } from "./rightInspector/gitDiffInspector.vue";
import { fetchGitStatus, isAbortError } from "./gitApi";

const {
  browser: browserBridge,
  workspace: workspaceStore,
  pendingDirectory,
  pendingPulseTarget,
  pendingNewsDraft,
  hasInsetTitlebar,
  hostCapabilities,
  kernelPrefs,
  kernelRegistry,
  kernelUpdateIds,
  rememberKernel,
  isStandaloneApp = false,
  pane,
  appMode,
  useMenuCommand,
  appShortcutHint,
  agentScopeKey,
  toast,
  confirmDialog,
  exitHarness,
  staysInBackground,
  registerLeaveGuard,
  components: { agent, kernelChooser, settings, actionButton, dropdownItem, dropdownMenu, modalDialog, popoverPanel, spinnerIcon, textInput, workspacePicker, harnessMark },
} = useHost();

const hasRouter = Boolean(getCurrentInstance()?.appContext.config.globalProperties.$router);
const route = hasRouter ? useRoute() : undefined;
const isGuidePreview = computed(() => route?.query.guidePreview === "1");

const previewProjects = [
  { name: "coda-runtime", directory: "~/Code/coda/crates/codaRuntime" },
  { name: "design-tokens", directory: "~/Code/coda/packages/tokens" },
  { name: "worker-collab", directory: "services/workspace" },
];
const projectOrderStorageKey = "coda.harness.projectOrder";
const pinnedProjectsStorageKey = "coda.harness.pinnedProjects";

function loadSavedStringArray(key: string): string[] {
  if (typeof localStorage === "undefined") return [];
  try {
    const raw = localStorage.getItem(key);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    return Array.isArray(parsed) ? parsed.filter((item): item is string => typeof item === "string" && item.length > 0) : [];
  } catch {
    return [];
  }
}

function saveStringArray(key: string, values: readonly string[]) {
  if (typeof localStorage === "undefined") return;
  try {
    localStorage.setItem(key, JSON.stringify(values));
  } catch { /* 忽略存储异常 */ }
}

const projectList = toRef(workspaceStore, "projectList");
const stableProjectOrder = ref<string[]>(loadSavedStringArray(projectOrderStorageKey));
const pinnedProjects = ref<string[]>(loadSavedStringArray(pinnedProjectsStorageKey));
const preferences = useSessionPreferences();
const { pinnedSessions, archivedExternalSessions, onTogglePinSession } = preferences;
function consumePendingDirectory(): string {
  if (!pendingDirectory?.value) return "";
  const dir = pendingDirectory.value;
  pendingDirectory.value = undefined;
  return dir;
}

function recentProjectDirectory() {
  const saved = workspaceStore.project?.directory;
  let recent: HarnessProject | undefined;
  for (const project of projectList.value) {
    if (project.directory === saved) return saved;
    if ((project.lastOpenedAt ?? 0) > (recent?.lastOpenedAt ?? 0)) recent = project;
  }
  return recent?.directory;
}

// 没有记录时留在工程选择页，避免启动校验把列表首项写成最近使用的工程。
const initialDirectory = consumePendingDirectory() || recentProjectDirectory() || "";
const currentDirectory = ref(initialDirectory);
function primaryOf(directory: string) {
  return projectList.value.find(item => item.directory === directory)?.primaryDirectory ?? directory;
}
const expandedProjects = reactive(new Set(initialDirectory ? [primaryOf(initialDirectory)] : []));

function toggleProjectFold(directory: string) {
  if (!expandedProjects.delete(directory)) expandedProjects.add(directory);
}

watch(
  [projectList, currentDirectory],
  () => {
    const present = new Set<string>();
    const incoming: string[] = [];
    for (const item of projectList.value) {
      if (!present.has(item.directory)) {
        present.add(item.directory);
        incoming.push(item.directory);
      }
    }
    if (currentDirectory.value && !present.has(currentDirectory.value)) {
      present.add(currentDirectory.value);
      incoming.push(currentDirectory.value);
    }
    // 已有工程严格保持原有视觉顺序，切换项目不重排；新添加工程追加到末尾。
    const nextOrder = stableProjectOrder.value.filter(dir => present.has(dir));
    const existing = new Set(nextOrder);
    for (const dir of incoming) {
      if (!existing.has(dir)) {
        nextOrder.push(dir);
        existing.add(dir);
      }
    }
    const changed = nextOrder.length !== stableProjectOrder.value.length
      || nextOrder.some((dir, idx) => dir !== stableProjectOrder.value[idx]);
    if (changed) {
      stableProjectOrder.value = nextOrder;
      saveStringArray(projectOrderStorageKey, nextOrder);
    }
    const nextPinned = pinnedProjects.value.filter(dir => present.has(dir));
    if (nextPinned.length !== pinnedProjects.value.length) {
      pinnedProjects.value = nextPinned;
      saveStringArray(pinnedProjectsStorageKey, nextPinned);
    }
  },
  { immediate: true, deep: true },
);

const worktreeGroups = useWorktreeGroups();
const displayProjects = computed<readonly HarnessProject[]>(() => {
  if (!projectList.value.length && !currentDirectory.value) {
    return isGuidePreview.value ? [...previewProjects] : [];
  }
  const byDir = new Map<string, HarnessProject>();
  for (const item of projectList.value) {
    byDir.set(item.directory, item);
  }
  if (currentDirectory.value && !byDir.has(currentDirectory.value)) {
    byDir.set(currentDirectory.value, {
      directory: currentDirectory.value,
      name: projectBaseName(currentDirectory.value),
    });
  }
  const ordered: HarnessProject[] = [];
  const seen = new Set<string>();
  for (const dir of stableProjectOrder.value) {
    const item = byDir.get(dir);
    if (item && !seen.has(dir)) {
      ordered.push(item);
      seen.add(dir);
    }
  }
  for (const item of byDir.values()) {
    if (!seen.has(item.directory)) {
      ordered.push(item);
      seen.add(item.directory);
    }
  }
  const pinnedSet = new Set(pinnedProjects.value);
  const sorted = pinnedSet.size
    ? [...ordered.filter(item => pinnedSet.has(item.directory)), ...ordered.filter(item => !pinnedSet.has(item.directory))]
    : ordered;
  return worktreeGroups.group(sorted);
});

// 左栏按项目展示，搜索、会话索引和远端绑定继续使用逐目录的 displayProjects。
const projectGroups = computed(() => {
  const groups = new Map<string, ProjectGroup>();
  for (const primary of displayProjects.value) {
    if (!primary.primaryDirectory) groups.set(primary.directory, { primary, folders: [primary], selected: primary });
  }
  for (const item of projectList.value) {
    if (!item.primaryDirectory) continue;
    const group = groups.get(item.primaryDirectory);
    if (!group) continue;
    group.folders.push(item);
    if (item.directory === currentDirectory.value) group.selected = item;
  }
  return [...groups.values()];
});

// 工作树工程（设计 §3.4）：左栏把工作树工程缩进排在主工程之后，并标出分支。
const worktreeRail = computed(() => worktreeGroups.railMarks(displayProjects.value));

const piStageRef = ref<HTMLElement>();
type ExternalKernel = Exclude<HarnessKernelId, "codacli">;
type ClaudeFamily = "claude" | "claudeCode";
// 空表示还没选定内核，中栏显示选择页；`codacli` 只用来查看以前的 Coda 会话，不能发消息。
const activeKernel = ref<HarnessKernelId | null>(null);
const preferredCodexKernel = ref<"acp:codex" | "tui:codex" | null>(null);
const codexActive = computed(() => activeKernel.value === "acp:codex" || activeKernel.value === "tui:codex");
const remoteAdapter = computed(() => activeKernel.value === "tui:codex" ? "codex" : activeKernel.value === "tui:agy" ? "agy" : "claudeCode");
const preferredAgyKernel = ref<"acp:agy" | "tui:agy" | null>(null);
const preferredClaudeFamily = ref<ClaudeFamily>();
/** 中栏两种会话视图（本机内核、远程终端）给页面用的方法。 */
type StageView = {
  hasDraft(): boolean;
  draftRevision?: symbol;
  focusInput(): void;
  fillPrompt(prompt: string, options?: { append?: boolean }): boolean;
  send(text: string): Promise<"sent" | "filled" | ""> | "sent" | "";
  addQuote(quote: HarnessQuoteItem): boolean;
  scrollToBottom(): void;
};
const acpViewRef = ref<StageView>();
const ccViewRef = ref<StageView>();
const stageView = () => (isAcpKernel(activeKernel.value) ? acpViewRef.value : isRemoteTuiKernel(activeKernel.value) ? ccViewRef.value : undefined);
const quoteContextKey = computed(() => `${currentDirectory.value}\0${activeKernel.value}\0${displaySessionFile.value}`);

function onQuoteReply(quote: HarnessQuoteItem, done?: (accepted: boolean) => void) {
  const view = stageView();
  if (!view) toast.warning(viewingOld.value ? "以前的 Coda 会话只能查看，请先新建对话" : activeKernel.value ? "当前会话尚未就绪，请稍后再试" : "请先选择内核");
  done?.(view?.addQuote(quote) ?? false);
}

// 「变更」页引用代码：对话此刻被右栏盖住时提示一句，否则输入框里直接可见。
function onInspectorQuote(quote: HarnessQuoteItem, done?: (accepted: boolean) => void) {
  return onQuoteReply(quote, accepted => {
    if (accepted && (effectiveNarrow.value || centerDockHidden.value)) toast.success("已加到对话输入框");
    done?.(accepted);
  });
}
const kernelSwitchRef = ref<HTMLElement>();
const kernelMenuRef = ref<{ handleClose(): void }>();
const kernelThumbLeft = ref(0);
const kernelThumbWidth = ref(0);
const kernelThumbReady = ref(false);
const kernelThumbStyle = computed(() => ({
  width: `${kernelThumbWidth.value}px`,
  transform: `translateX(${kernelThumbLeft.value}px)`,
}));
let kernelSwitchObserver: ResizeObserver | undefined;

function updateKernelThumb() {
  const btn = kernelSwitchRef.value?.querySelector<HTMLElement>(".kernelSwitchBtn.active");
  if (!btn?.offsetWidth) {
    kernelThumbReady.value = false;
    return;
  }
  // 顶栏变宽、整条重新显示时，窄屏菜单的按钮已隐藏，菜单一并收起，免得留在屏幕角上。
  kernelMenuRef.value?.handleClose();
  kernelThumbLeft.value = btn.offsetLeft;
  kernelThumbWidth.value = btn.offsetWidth;
  kernelThumbReady.value = true;
}

watch(kernelSwitchRef, (el, prev) => {
  if (prev && kernelSwitchObserver) kernelSwitchObserver.unobserve(prev);
  if (!el) {
    kernelThumbReady.value = false;
    return;
  }
  if (typeof ResizeObserver !== "undefined") {
    kernelSwitchObserver ??= new ResizeObserver(() => updateKernelThumb());
    kernelSwitchObserver.observe(el);
  }
  void nextTick(updateKernelThumb);
});

// 回合结束：投递等着的联调来信，刷新右栏 Git 状态与该工程的会话列表（各供应商共用）。
function onAcpTurnSettled(store: AcpSessionStore, sessionId: string) {
  linkStore.pump();
  const dir = acpDirectoryOf(store, sessionId) || currentDirectory.value;
  if (!dir || dir === currentDirectory.value) {
    rightInspectorRef.value?.refreshAfterTurn();
    if ((!rightInspectorRef.value || !gitTabVisible.value) && currentDirectory.value) {
      void refreshGitSummary(currentDirectory.value);
    }
  }
  if (dir) void store.loadDirectorySessions(dir);
}

// 每个外部内核供应商一个会话存储（自己的事件流、会话表与左栏历史）；文件键里的供应商决定会话归哪个存储。
// 宿主拦下发送时，本页的同步状态可能还没更新到：先取一次再打开审阅。
const onReviewRequired = async () => {
  if (!mirrorPendingCount.value) await syncStore.load();
  openMirrorReview();
};
function createStore(vendor: LocalAcpVendor, label: string, revision = "") {
  const store: AcpSessionStore = createAcpSessionStore({
    vendor, label, revision, onTurnSettled: id => onAcpTurnSettled(store, id), onReviewRequired,
    onCarried: (directory, from, to) => preferences.renameSession(directory, from, to),
  });
  return store;
}

const acpStores = shallowReactive(Object.fromEntries(
  builtinAcpVendors.map(id => [id, createStore(id, kernelLabels[id])]),
) as Record<LocalAcpVendor, AcpSessionStore>);
const { agy: acpStore, dsh: dshStore, codex: codexStore } = acpStores;
// 右栏、会话投影和展开历史共用同一份可变列表。
const allAcpStores = shallowReactive<AcpSessionStore[]>(Object.values(acpStores));
const registeredKernels = computed(() => allAcpStores.filter(store => isGenericAcpVendor(store.vendor)).map(store => ({
  id: store.vendor, label: store.label, available: Boolean(store.status.value?.available),
  version: store.status.value?.binaryVersion, error: store.status.value?.error || store.startError.value,
})));

// Codex 本机轻量探测与远端主机各自决定可用性。

const codexKernelVisible = computed(() =>
  !isGuidePreview.value && kernelShown("codex") && (codexActive.value || codexStore.detected.value || remoteSession.hosts.value.length > 0),
);
// 手填的路径已失效时用远程主机上的；没有主机仍进本机，那里写着原因。
const codexSwitchTarget = computed(() => preferredCodexKernel.value
  ?? (codexStore.status.value?.available || (codexStore.detected.value && !remoteSession.hosts.value.length) ? "acp:codex" : "tui:codex"));
const codexAuthRequired = computed(() =>
  Boolean(codexStore.status.value?.available) && codexStore.status.value?.authState === "authRequired",
);

const acpKernelAvailable = computed(() => Boolean(acpStore.status.value?.available));
const acpAuthRequired = computed(() =>
  acpKernelAvailable.value && acpStore.status.value?.authState === "authRequired",
);
const agySwitchTarget = computed<"acp:agy" | "tui:agy">(() =>
  preferredAgyKernel.value ?? (acpKernelAvailable.value ? "acp:agy" : "tui:agy"),
);

const kernelFamilyIds = computed<readonly HarnessKernelFamily[]>(() => [
  "agy", "claudeCode", "codex", "dsh", "grok", "claude", ...registeredKernels.value.map(item => item.id),
]);

function kernelLabel(family: HarnessKernelFamily) {
  return isGenericAcpVendor(family) ? acpStores[family]?.label ?? family : kernelLabels[family];
}

// 旧 Coda 会话与还没选内核时为空。
function kernelFamily(kernel: HarnessKernelId | null): HarnessKernelFamily | null {
  return !kernel || kernel === "codacli" ? null : kernel.slice(4) as HarnessKernelFamily;
}

// 正在使用的内核总是显示，免得从左栏打开旧会话后切换条上没有选中项。
function kernelShown(family: HarnessKernelFamily): boolean {
  return chooserFamilies.value.includes(family) || kernelFamily(activeKernel.value) === family;
}

// Claude 的两个位置各有偏好键和会话前缀。只合并选择入口，点击时仍使用具体位置。
function isClaudeFamily(family: HarnessKernelFamily | "" | null | undefined): family is ClaudeFamily {
  return family === "claude" || family === "claudeCode";
}

const claudeSwitchFamily = computed<ClaudeFamily>(() => {
  const active = kernelFamily(activeKernel.value);
  if (isClaudeFamily(active)) return active;
  if (!kernelShown("claude")) return "claudeCode";
  if (!kernelShown("claudeCode")) return "claude";
  const prefs = kernelPrefs?.value;
  for (const id of [preferredClaudeFamily.value, prefs?.default, prefs?.last]) {
    if (isClaudeFamily(id) && kernelReady(id)) return id;
  }
  if (kernelReady("claude") || (acpStores.claude.detected.value && !kernelReady("claudeCode"))) return "claude";
  return "claudeCode";
});

// 切到某家内核时用的位置：正在用的就是当前位置，其他按上次的选择或本机是否可用。
function kernelTarget(family: HarnessKernelFamily): ExternalKernel {
  if (kernelFamily(activeKernel.value) === family) return activeKernel.value as ExternalKernel;
  switch (family) {
    case "agy": return agySwitchTarget.value;
    case "claudeCode": return "tui:claudeCode";
    case "codex": return codexSwitchTarget.value;
    default: return `acp:${family}`;
  }
}

// 标志角上的提示点，内容是悬停说明；空串表示没有。
function kernelWarning(family: HarnessKernelFamily): string {
  if (family === "agy" && acpAuthRequired.value && (activeKernel.value === "acp:agy" || agySwitchTarget.value === "acp:agy")) {
    return "尚未登录官方 Antigravity 账号";
  }
  if (family === "codex" && codexAuthRequired.value && kernelTarget(family) === "acp:codex") {
    return "尚未登录本机 Codex 账号（也可使用 Coda 模型）";
  }
  if (family === "claude" && acpStores.claude.status.value?.authState === "authRequired") {
    return acpStores.claude.activeSession.value?.router ? "" : "尚未登录 Claude Code（也可使用 Coda 模型）";
  }
  if (family === "grok" && acpStores.grok.status.value?.authState === "authRequired") {
    return acpStores.grok.activeSession.value?.router ? "" : "尚未登录 Grok Build（也可使用 Coda 模型）";
  }
  return family === "dsh" && dshStore.versionBlocked.value ? "本机 DeepSeek Harness 的版本暂未经 Coda 验证" : "";
}

// 顶栏切换条与窄屏菜单共用。本机与远程的同一家只占一项。
const kernelChoices = computed(() => kernelFamilyIds.value
  .filter(family => {
    if (family === "claude") return false;
    if (family === "claudeCode") return kernelShown(claudeSwitchFamily.value);
    if (family === "codex") return codexKernelVisible.value;
    if (!kernelShown(family)) return false;
    if (family === "dsh" || family === "grok") {
      return !isGuidePreview.value && (acpStores[family].detected.value || activeKernel.value === `acp:${family}`);
    }
    return true;
  })
  .map(entry => {
    const family = entry === "claudeCode" ? claudeSwitchFamily.value : entry;
    return {
      family: entry,
      label: kernelLabel(entry),
      target: kernelTarget(family),
      active: kernelFamily(activeKernel.value) === family,
      warning: kernelWarning(family),
    };
  }));
// 选择页自己列出各内核，此时顶栏不再重复；未打开工程、旧会话的子会话与引导预览下也没有内核可选。
const kernelSwitchShown = computed(() =>
  Boolean(activeKernel.value && currentDirectory.value) && !isGuidePreview.value && !viewedParent.value);
const currentKernel = computed(() => (kernelSwitchShown.value ? kernelChoices.value.find(kernel => kernel.active) : undefined));

function kernelReady(family: HarnessKernelFamily): boolean {
  const hasHost = remoteSession.hosts.value.length > 0;
  switch (family) {
    case "agy": return acpKernelAvailable.value || hasHost;
    case "claudeCode": return hasHost;
    case "codex": return codexStore.detected.value || hasHost;
    case "dsh": return dshStore.detected.value && !dshStore.versionBlocked.value;
    default: return Boolean(acpStores[family]?.status.value?.available);
  }
}

// 打开工程与新建对话用的内核：设置里的默认、正在用的、上次用的，再是唯一能用的；都没有就为空，由主人在选择页里选。
function freshKernel(): ExternalKernel | null {
  const prefs = kernelPrefs?.value;
  const active = kernelFamily(activeKernel.value);
  const usable = chooserFamilies.value.filter(id => id === active || kernelReady(id));
  const family = [prefs?.default, active, prefs?.last].find(id => id && usable.includes(id))
    || (usable.length === 1 ? usable[0] : undefined);
  if (!family && usable.length === 2 && usable.every(isClaudeFamily)) return kernelTarget(claudeSwitchFamily.value);
  return family ? kernelTarget(family) : null;
}

// 要在本机执行的请求用的内核：默认、上次用的，再是第一个能用的本机内核；一个都没有为空。
function freshLocalKernel(): ExternalKernel | null {
  const prefs = kernelPrefs?.value;
  const usable = chooserFamilies.value.filter(id => id !== "claudeCode" && acpStores[id].status.value?.available
    && (id !== "dsh" || !dshStore.versionBlocked.value));
  const family = [prefs?.default, prefs?.last].find(id => id && usable.includes(id)) || usable[0];
  return family && family !== "claudeCode" ? `acp:${family}` : null;
}

const probing = ref(!isGuidePreview.value);
// 主人点了「换个内核」：停在选择页，不自动回到上次用的。
const choosing = ref(false);

// 只做轻量探测（`connect=0`，不拉起进程）。
let refreshSequence = 0;
const pendingRegistry = new Set<AcpSessionStore>();
if (kernelRegistry) {
  const unregister = kernelRegistry.registerQueueCheck(id =>
    id !== "claudeCode" && Boolean(acpStores[id]?.unfinished.value.queued));
  onBeforeUnmount(unregister);
  watch(kernelRegistry.revision, () => { if (!isGuidePreview.value) void refreshKernels(); });
}
watch(() => allAcpStores.map(store => store.unfinished.value.queued), () => {
  if ([...pendingRegistry].some(store => !store.unfinished.value.queued)) void refreshKernels();
});
async function refreshKernels() {
  const seq = ++refreshSequence;
  try {
    const { kernels } = await useHost().acp.request<AcpRegistry>("GET", "/registry");
    if (seq !== refreshSequence) return;
    const registered = new Map(kernels.map(item => [item.kernel, item]));
    for (const store of allAcpStores) {
      if (!isGenericAcpVendor(store.vendor)) continue;
      if (!pendingRegistry.has(store) && registered.get(store.vendor)?.revision === store.revision) continue;
      if (store.unfinished.value.queued) {
        // 下载期间新排入的消息仍可在旧会话撤回。清空队列后再处理已到达的登记变更。
        if (!pendingRegistry.has(store)) toast.warning(`${store.label} 登记已变更，请先取回待发消息`);
        store.dispose();
        pendingRegistry.add(store);
        continue;
      }
      pendingRegistry.delete(store);
      if (activeKernel.value === store.kernel) chooseKernel();
      store.dispose();
      delete acpStores[store.vendor];
    }
    for (const { kernel, label, revision } of kernels) {
      if (isGenericAcpVendor(kernel) && !acpStores[kernel]) {
        acpStores[kernel] = createStore(kernel, label, revision);
      }
    }
    allAcpStores.splice(0, allAcpStores.length, ...Object.values(acpStores));
  } catch (error) {
    if (seq !== refreshSequence) return;
    const { status } = error as { status?: number };
    if (status !== 404 && status !== 403) toast.warning(error instanceof Error ? error.message : "读取内核登记表失败");
  }
  await Promise.allSettled(allAcpStores.filter(store => !pendingRegistry.has(store)).map(store =>
    store.refreshStatus(store === activeAcpStore.value && store.status.value?.authState === "authRequired"),
  ));
}

// 还没选定内核时自动定一个：默认或上次用的一探测到就用，其余等全部探测完，免得先进了别的。
function settleKernel() {
  if (activeKernel.value || choosing.value || !currentDirectory.value || switchingDirectory.value) return;
  const preferred = kernelPrefs?.value.default || kernelPrefs?.value.last;
  if (probing.value && !(preferred && (preferred === "claudeCode" || acpStores[preferred]?.status.value) && kernelReady(preferred))) return;
  const kernel = freshKernel();
  if (kernel) selectKernel(kernel);
}

function chooseKernel() {
  if (switchingDirectory.value) return;
  choosing.value = true;
  activeKernel.value = null;
}

const chooserFamilies = computed(() => {
  const shown = kernelFamilyIds.value.filter(id => !kernelPrefs?.value.hidden.includes(id));
  return shown.length ? shown : kernelFamilyIds.value;
});
// 选择页标出各内核进入草稿后实际使用的主机。
const chooserHosts = computed(() => {
  const hosts = remoteSession.hosts.value;
  const directory = currentDirectory.value;
  function alias(adapter: HarnessCcAdapter) {
    const draft = ccStore.drafts.get(ccDraftKey(adapter, directory));
    const { hostId } = ccStore.draftLocation(directory, draft?.location);
    const host = hosts.find(item => item.hostId === hostId);
    // 已移除的主机不能被静默替换，保留进入草稿并重选的入口。
    return host?.alias ?? (draft?.location?.hostId && hosts.length ? "" : undefined);
  }
  return { agy: alias("agy"), claudeCode: alias("claudeCode"), codex: alias("codex") };
});

async function pickKernel(family: HarnessKernelFamily) {
  // 刚装好的内核先更新探测结果，才知道该用本机还是远程。
  const store = family === "claudeCode" ? undefined : acpStores[family];
  if (store && !store.status.value?.available) await store.refreshStatus(false);
  if (activeKernel.value) return;
  // 与选择页写的一致：本机的用不了就用远程主机上的，哪怕上次用的是本机。
  if ((family === "agy" || family === "codex" || family === "claudeCode") && !store?.status.value?.available && chooserHosts.value[family]) {
    selectKernel(`tui:${family}`);
  } else if (!isGenericAcpVendor(family) || store?.status.value?.available) {
    selectKernel(kernelTarget(family));
  }
}

const ccDraftHostId = ref("");
// 仅本机 Antigravity / Codex、远程 Antigravity / Claude Code 支持账号额度；本机还需检查 usage 能力。
const activeQuotaKernel = computed<QuotaKernel | null>(() => {
  const kernel = activeKernel.value;
  if (kernel !== "acp:agy" && kernel !== "acp:codex" && kernel !== "tui:agy" && kernel !== "tui:claudeCode") return null;
  if (kernel === "acp:agy" && acpStore.features.value.usage === false) return null;
  if (kernel === "acp:codex" && codexStore.features.value.usage === false) return null;
  return kernel;
});
const activeQuotaAcpAvailable = computed(() =>
  activeKernel.value === "acp:codex" ? Boolean(codexStore.status.value?.available) : acpKernelAvailable.value,
);
const activeQuotaAcpAuthRequired = computed(() =>
  activeKernel.value === "acp:codex"
    ? Boolean(codexStore.status.value?.available) && !codexStore.status.value?.capabilities?.logout
    : acpAuthRequired.value,
);
const activeQuotaAcpTier = computed(() =>
  activeKernel.value === "acp:codex"
    ? (codexStore.activeSession.value?.tier?.name || codexStore.status.value?.tier?.name || "")
    : activeAcpTier.value,
);
const activeQuotaHostId = computed(() => {
  if (!isRemoteTuiKernel(activeKernel.value)) return "";
  if (ccStore.activeSession.value?.hostId) return ccStore.activeSession.value.hostId;
  if (ccDraftHostId.value) return ccDraftHostId.value;
  return currentMirror.value?.binding.hostId || remoteSession.selectedHostId.value || remoteSession.hosts.value[0]?.hostId || "";
});
const activeQuotaHostAlias = computed(() => {
  const id = activeQuotaHostId.value;
  return id ? remoteSession.hosts.value.find(item => item.hostId === id)?.alias ?? "" : "";
});
const activeQuotaHostConnected = computed(() => {
  const id = activeQuotaHostId.value;
  return Boolean(id && remoteSession.hostStates.value[id]?.status === "connected");
});
const activeQuotaTerminalId = computed(() => {
  if (activeKernel.value !== "tui:claudeCode") return undefined;
  const term = ccStore.activeTerminal.value;
  return term && term.status !== "ended" ? term.terminalId : undefined;
});
const activeQuotaModel = computed(() => {
  if (activeKernel.value === "acp:agy") {
    const opt = acpStore.activeSession.value?.configOptions.find(item => item.category === "model" || item.id === "model");
    return opt?.currentValue ?? "";
  }
  if (activeKernel.value === "acp:codex") {
    // 选项值是 JSON 编码的来源加模型 ID；用 Coda 模型时不占 ChatGPT 额度，按默认的一组显示。
    const model = parseModelValue(findModelOption(codexStore.activeSession.value?.configOptions ?? [])?.currentValue ?? "");
    return model?.route === "codex" ? model.model : "";
  }
  if (isRemoteTuiKernel(activeKernel.value)) {
    const conv = ccStore.activeConversation.value;
    return conv?.live?.model || conv?.meta.model || ccStore.activeSession.value?.model || "";
  }
  return "";
});
const activeAcpTier = computed(() =>
  acpStore.activeSession.value?.tier?.name || acpStore.status.value?.tier?.name || "",
);

const agentView = ref<AgentHandle>();
const directoryPickerRef = ref<WorkspacePickerHandle>();
const rightInspectorRef = ref<InstanceType<typeof harnessInspectorPanel>>();

const { navigate, pending: pendingProjectAction, switchingDirectory } = useProjectNavigation(runProjectAction, toast);
const pickingDirectory = computed(() => switchingDirectory.value || Boolean(directoryPickerRef.value?.selecting));
const agentVisible = ref(true);
const searchModalVisible = ref(false);
const searchModalRef = ref<InstanceType<typeof harnessSearchModal>>();
const settingsVisible = ref(false);
const editingProject = ref<HarnessProjectSettings>();
// 从会话里的入口（如 DeepSeek Harness 的「登录 Coda 账号」「去设置添加供应商」）打开设置时要切到的分类；关闭后清掉，免得下次手动打开也跳栏。
const settingsPanel = ref<string>();
function openSettingsPanel(panel: string) {
  settingsPanel.value = panel;
  settingsVisible.value = true;
}
watch(settingsVisible, visible => {
  if (visible) return;
  settingsPanel.value = undefined;
  if (isGuidePreview.value) return;
  // 设置里可能装了、换了内核，也可能登录了 Coda 账号、加了供应商：停在登录卡上的内核要连一次才知道能用了。
  void refreshKernels();
});
const activeRecentDirectory = ref<string | null>(null);
const subAgentsVisible = ref(false);
const editingTitle = ref(false);
const titleDraft = ref("");
const titleInputRef = ref<{ select?: () => void }>();

const hasWorkspace = computed(() => Boolean(currentDirectory.value) || isGuidePreview.value);
const displayDirectory = computed(() =>
  currentDirectory.value || (isGuidePreview.value ? (previewProjects[0]?.directory ?? "") : ""),
);
const displayProjectName = computed(() => {
  const dir = displayDirectory.value;
  if (!dir) return "";
  return displayProjects.value.find(item => item.directory === dir)?.name || projectBaseName(dir);
});

const gitSummary = reactive<GitSummary>({
  isRepo: false,
  branch: "",
  changedCount: 0,
  prefix: "",
  repoRoot: "",
});
let gitSummaryAbort: AbortController | undefined;
let gitSummarySeq = 0;

const pageRef = ref<HTMLElement>();
const narrowDrawerSlotRef = ref<HTMLElement>();
let disposeScrollReveal: (() => void) | undefined;
const {
  workspaceRef, leftDockRef, centerDockRef, rightDockRef, resizingSide, effectiveNarrow,
  leftDrawerOpen, rightDrawerOpen, rightDrawerMaximized, inspectorMaximized, maximizedChatOpen, centerRightSwapped,
  leftDockHidden, rightResizerHidden, rightDockHidden, centerDockHidden, rightCollapsed,
  leftSidebarOpen, rightSidebarOpen, stageReserveLeft, stageReserveRight, inspectorReserveLeft, inspectorReserveRight,
  minLeftWidth, maxLeftWidth, minRightSlotWidth, maxRightWidth, effectiveColumnWidths,
  leftDockStyle, leftDockInnerStyle, centerDockStyle, rightDockStyle, rightDockInnerStyle,
  onResizerPointerDown, onResizerPointerMove, finishResize, resetColumnWidth, onResizerKeydown,
  toggleCenterRightSwap, toggleInspectorMaximize, closeRightDrawer, toggleLeftSidebar, expandRight, collapseRight, toggleRightSidebar,
} = useHarnessColumns(() => Boolean(rightInspectorRef.value?.isDirty()));

const {
  remoteSession, ccStore, syncStore, inspectorTab, remoteFaceOpen, emptyRemoteOpen, emptyRemoteTab,
  mirrorOf, currentMirror, currentMirrorTitle, mirrorReviewPopoverOpen, mirrorPendingCount, openMirrorReview,
  overallTone, toneOf, toneText, reconnectTarget, reconnectMirror, focusMirrorTerminal, focusRemoteTarget,
  openCcTerminal, openRemoteForCc, showRemoteFiles, toggleRemoteInspector, toggleEmptyRemote, openRemoteAdd, disposeRemotePanel,
} = useRemotePanel({
  currentDirectory, activeKernel, allAcpStores, hasWorkspace, isGuidePreview, effectiveNarrow, rightSidebarOpen, expandRight,
});

const browserTabSessionId = ref<string | undefined>(undefined);
const activeBrowserSummary = computed(() => {
  const list = browserBridge?.sessions.value ?? [];
  if (!list.length) return undefined;
  if (browserTabSessionId.value) {
    const matched = list.find(item => item.browserSessionId === browserTabSessionId.value);
    if (matched) return matched;
  }
  return list.find(item => item.attention === "sensitiveInput")
    ?? list.find(item => item.control === "human")
    ?? list[0];
});
const browserRunning = computed(() => activeBrowserSummary.value?.status === "running");
const browserAttention = computed(() => activeBrowserSummary.value?.attention === "sensitiveInput");
const browserControl = computed<"agent" | "human" | undefined>(() => activeBrowserSummary.value?.control);

// 页面在屏上（分屏时非活动分区也算）：渲染、已读标记与浏览器预览按它；快捷键与切换工程等交接仍只认活动分区（appMode）。
const pageVisible = computed(() => pane?.isVisible() ?? appMode.value === "harness");
const gitTabVisible = computed(() => rightSidebarOpen.value && inspectorTab.value === "git");

const projection = useSessionProjection({
  currentDirectory, displayProjects, activeKernel, acpStores, allAcpStores, ccStore, archivedExternalSessions, isGuidePreview,
  previewDirectory: previewProjects[0]!.directory,
  viewed: computed(() => pageVisible.value && !centerDockHidden.value),
});
const {
  agentState, onAgentStateChange, loadingDirectories, failedDirectories, loadProjectSessions, refreshAllProjectSessions,
  displaySessionsByDirectory, displayHistory, displaySessionFile, displaySessionName, isAnySessionRunning,
  isCurrentSessionDraft, hasListedUnread, sessionRunning, sessionUnread, parseAcpTarget, activeAcpStore,
  viewingOld, viewedParent, viewedSubAgents, railParent, railChildren,
} = projection;
const activeAcpLabel = computed(() => activeAcpStore.value?.label ?? kernelLabels.agy);

watch(
  [probing, choosing, currentDirectory, switchingDirectory, activeKernel, () => kernelFamilyIds.value.filter(kernelReady).join()],
  settleKernel,
);
watch(activeKernel, kernel => {
  if (kernel) choosing.value = false;
  const family = kernelFamily(kernel);
  if (isClaudeFamily(family)) preferredClaudeFamily.value = family;
  if (family) rememberKernel?.(family);
});
// 正在看的旧会话被删除或归档：没有内容可看，回到能用的内核。
watch(
  () => viewingOld.value && !switchingDirectory.value && !agentState.loading && !agentState.historyLoading && !agentState.sessionFile,
  gone => {
    if (gone) activeKernel.value = null;
  },
);

// 旧会话换内核继续：能接着聊的本机内核。
const continueKernels = computed(() => allAcpStores
  .filter(store => kernelReady(store.vendor) && store.status.value?.available && chooserFamilies.value.includes(store.vendor))
  .map(({ vendor, label }) => ({ vendor, label })));

function continueOld(vendor: LocalAcpVendor) {
  const file = agentState.sessionFile;
  if (!file || switchingDirectory.value) return;
  const directory = currentDirectory.value;
  const draft = reusableAcpDraft(acpStores[vendor], directory);
  const target: AcpDraftTarget = {
    vendor, directory, sessionId: "", fresh: true,
    grokCoda: (vendor === "grok" || vendor === "claude") && Boolean(draft?.router),
  };
  keepAcpDraft(target, { text: "", attachments: [], ...takeAcpDraft(target), continueFrom: { file, title: agentState.name } });
  selectKernel(acpStores[vendor].kernel);
}

const leftToggleLabel = computed(() => {
  if (leftSidebarOpen.value) return "收起左栏";
  return hasListedUnread.value ? "展开左栏（有已完成未查看的对话）" : "展开左栏";
});
const leftToggleTitle = computed(() => {
  const hint = appShortcutHint?.("toggleSidebar");
  const base = leftSidebarOpen.value ? "收起左栏" : "展开左栏";
  const withKey = hint ? `${base} (${hint})` : base;
  return !leftSidebarOpen.value && hasListedUnread.value
    ? `${withKey} · 有已完成未查看的对话`
    : withKey;
});
const rightToggleTitle = computed(() => {
  const label = rightSidebarOpen.value ? "收起右栏" : "展开右栏";
  const hint = appShortcutHint?.("harness.toggleRight");
  return hint ? `${label} (${hint})` : label;
});
const maximizeToggleTitle = computed(() => {
  const label = effectiveNarrow.value
    ? (rightDrawerMaximized.value ? "还原右栏" : "放大右栏")
    : (inspectorMaximized.value ? "还原三栏视图" : "放大右栏");
  const hint = appShortcutHint?.("harness.toggleMaximize");
  return hint ? `${label} (${hint})` : label;
});
function openGitInspector() {
  inspectorTab.value = "git";
  expandRight();
  void rightInspectorRef.value?.refreshGit();
}

function openSearchModal() {
  searchModalVisible.value = true;
}

function openFileInInspector(path: string, line?: number) {
  inspectorTab.value = "files";
  expandRight();
  void nextTick(() => {
    void rightInspectorRef.value?.openFile(path, line);
  });
}

// 中栏选区与链接层只在会话露着时响应。
const stageActive = computed(() => pageVisible.value && !centerDockHidden.value && !leftDrawerOpen.value && !rightDrawerOpen.value
  && !searchModalVisible.value && !settingsVisible.value && !editingProject.value && Boolean(currentDirectory.value));

/** 会话里的路径按哪里解析：远程会话在它的主机上，依次试终端用过的目录与会话目录。 */
const linkPlace = computed(() => {
  if (!isRemoteTuiKernel(activeKernel.value)) return currentDirectory.value ? { directories: [currentDirectory.value] } : undefined;
  const session = ccStore.activeSession.value;
  if (!session) return undefined;
  const terminal = ccStore.activeTerminal.value;
  return { hostId: session.hostId, directories: [...new Set([...(terminal ? dirsOf(terminal) : []), session.cwd])] };
});

function openBrowserInSidebar(sessionId?: string): boolean {
  if (isGuidePreview.value) return false;
  if (sessionId) browserTabSessionId.value = sessionId;
  inspectorTab.value = "browser";
  expandRight();
  return true;
}

watch(
  () => browserBridge?.sidebarRequest.value,
  request => {
    if (!request || isGuidePreview.value) return;
    openBrowserInSidebar(request.sessionId);
  },
);

function onSearchCommand(command: HarnessCommandId) {
  switch (command) {
    case "newChat":
      onNewChat();
      break;
    case "resumeChat":
      searchModalRef.value?.openConversations();
      break;
    case "pickDirectory":
      void pickProjectDirectory();
      break;
    case "refreshSessions":
      onRefreshSessions();
      break;
    case "tabGit":
      openGitInspector();
      break;
    case "tabFiles":
      inspectorTab.value = "files";
      expandRight();
      break;
    case "tabMemory":
      inspectorTab.value = "memory";
      expandRight();
      break;
    case "tabRemote":
      if (!isGuidePreview.value) {
        inspectorTab.value = "remote";
        expandRight();
        remoteSession.start();
      }
      break;
    case "tabRemoteFiles":
      if (!isGuidePreview.value) {
        inspectorTab.value = "remoteFiles";
        expandRight();
        remoteSession.start();
      }
      break;
    case "toggleLeft":
      toggleLeftSidebar();
      break;
    case "toggleRight":
      toggleRightSidebar();
      break;
    case "toggleSwap":
      if (!effectiveNarrow.value && !inspectorMaximized.value) toggleCenterRightSwap();
      break;
    case "toggleMaximize":
      toggleInspectorMaximize();
      break;
    case "openSettings":
      settingsVisible.value = true;
      break;
  }
}

function resetGitSummary() {
  gitSummaryAbort?.abort();
  gitSummarySeq++;
  gitSummary.isRepo = false;
  gitSummary.branch = "";
  gitSummary.changedCount = 0;
  gitSummary.prefix = "";
  gitSummary.repoRoot = "";
}

async function refreshGitSummary(dir: string) {
  if (!dir) return;
  if (isGuidePreview.value && !currentDirectory.value) {
    gitSummary.isRepo = true;
    gitSummary.branch = "dev";
    gitSummary.changedCount = 2;
    gitSummary.prefix = "";
    gitSummary.repoRoot = dir;
    return;
  }
  gitSummaryAbort?.abort();
  const controller = new AbortController();
  gitSummaryAbort = controller;
  const seq = ++gitSummarySeq;
  try {
    const data = await fetchGitStatus(dir, controller.signal, { summaryOnly: true });
    if (seq !== gitSummarySeq || dir !== displayDirectory.value) return;
    gitSummary.isRepo = Boolean(data.isRepo);
    gitSummary.branch = data.branch || "";
    if (!data.summaryOnly) {
      gitSummary.changedCount = data.entries.length;
    }
    gitSummary.prefix = data.prefix ?? "";
    gitSummary.repoRoot = data.repoRoot ?? "";
  } catch (error) {
    if (isAbortError(error) || seq !== gitSummarySeq || dir !== displayDirectory.value) return;
    gitSummary.isRepo = false;
    gitSummary.branch = "";
    gitSummary.changedCount = 0;
    gitSummary.prefix = "";
    gitSummary.repoRoot = "";
  }
}

watch(displayDirectory, () => {
  resetGitSummary();
});

watch(
  displayDirectory,
  dir => {
    if (!dir) return;
    if (!rightInspectorRef.value || !gitTabVisible.value) {
      void refreshGitSummary(dir);
    }
  },
  { flush: "post", immediate: true },
);

function onGitSummary(summary: GitSummary) {
  gitSummaryAbort?.abort();
  gitSummarySeq++;
  gitSummary.isRepo = summary.isRepo;
  gitSummary.branch = summary.branch;
  if (summary.changedCount !== undefined) {
    gitSummary.changedCount = summary.changedCount;
  }
  gitSummary.prefix = summary.prefix ?? "";
  gitSummary.repoRoot = summary.repoRoot ?? "";
}

function normalizeFsPath(raw: string): string {
  let normalized = raw.trim().replace(/\\/g, "/");
  if (/^\/\/wsl\$\//i.test(normalized)) {
    normalized = `//wsl.localhost/${normalized.slice(7)}`;
  }
  normalized = normalized.replace(/\/+$/, "");
  if (/^[a-zA-Z]:/.test(normalized) || normalized.startsWith("//")) {
    normalized = normalized.toLowerCase();
  }
  return normalized;
}

function isWithinPath(candidate: string, ancestor: string): boolean {
  const a = normalizeFsPath(ancestor);
  const c = normalizeFsPath(candidate);
  if (!a || !c) return false;
  return c === a || c.startsWith(`${a}/`);
}

function findRunningCheckoutKernels(targetDir: string): string[] {
  const kernels: string[] = [];
  const repoRoot = gitSummary.repoRoot;
  const matchesScope = (dir: string | undefined) => {
    if (!dir) return false;
    if (normalizeFsPath(dir) === normalizeFsPath(targetDir)) return true;
    return Boolean(repoRoot && isWithinPath(dir, repoRoot));
  };
  for (const store of allAcpStores) {
    if (store.busyIds.value.some(sessionId => matchesScope(acpDirectoryOf(store, sessionId)))) {
      kernels.push(store.label);
    }
  }
  if (checkingDirectories().some(matchesScope)) kernels.push("工作流的检查命令");
  return kernels;
}

async function beforeBranchCheckout(): Promise<boolean> {
  const dir = displayDirectory.value;
  if (!dir) return false;
  if (rightInspectorRef.value?.isDirty()) {
    toast.warning("右侧文件编辑器存在未保存修改，请先保存或放弃修改后再切换分支");
    return false;
  }
  const runningKernels = findRunningCheckoutKernels(dir);
  if (runningKernels.length > 0) {
    toast.warning(`当前工程或同仓库目录下仍有对话或后台任务正在执行（${runningKernels.join("、")}），请等待结束后再切换分支`);
    return false;
  }
  const trimmedPrefix = (gitSummary.prefix ?? "").replace(/\/+$/, "");
  const rootDiffers = Boolean(gitSummary.repoRoot)
    && normalizeFsPath(gitSummary.repoRoot!) !== normalizeFsPath(dir);
  if (trimmedPrefix || rootDiffers) {
    const scopeHint = trimmedPrefix ? `的子目录（${trimmedPrefix}）` : "的子目录";
    const repoHint = gitSummary.repoRoot ? `（${gitSummary.repoRoot}）` : "";
    const confirmed = await confirmDialog
      .confirm(
        `当前工程只是外层 Git 仓库${repoHint}${scopeHint}。切换分支会修改整个外层仓库的工作区文件，影响仓库根目录及同仓库下的其他目录，是否继续？`,
        "切换 Git 分支",
        {
          type: "warning",
          confirmButtonText: "继续切换",
          cancelButtonText: "取消",
        },
      )
      .catch(() => null);
    if (!confirmed) return false;
    // 弹窗确认期间复检未保存修改与运行回合，防止状态变化后误切分支。
    if (rightInspectorRef.value?.isDirty()) {
      toast.warning("右侧文件编辑器存在未保存修改，请先保存或放弃修改后再切换分支");
      return false;
    }
    const recheckKernels = findRunningCheckoutKernels(dir);
    if (recheckKernels.length > 0) {
      toast.warning(`当前工程或同仓库目录下仍有对话或后台任务正在执行（${recheckKernels.join("、")}），请等待结束后再切换分支`);
      return false;
    }
  }
  return true;
}

// 与切换分支同一条规则：同仓库还有回合或后台任务在跑时不放弃修改。
function beforeGitDiscard(): boolean {
  const kernels = findRunningCheckoutKernels(displayDirectory.value);
  if (!kernels.length) return true;
  toast.warning(`当前工程或同仓库目录下仍有对话或后台任务正在执行（${kernels.join("、")}），请等待结束后再放弃修改`);
  return false;
}

function onBranchSwitched(branch: string) {
  gitSummary.branch = branch;
  rightInspectorRef.value?.refreshAfterTurn();
  if ((!rightInspectorRef.value || !gitTabVisible.value) && displayDirectory.value) {
    void refreshGitSummary(displayDirectory.value);
  }
}


watch(
  kernelChoices,
  () => {
    void nextTick(updateKernelThumb);
  },
  { immediate: true },
);

provide(openTerminalChatKey, async terminalId => {
  const directory = currentDirectory.value;
  if (!directory) {
    toast.info("请先打开工程，再将终端接入中栏");
    return;
  }
  const target = remoteSession.terminals.value.find(t => t.terminalId === terminalId);
  if (!target || target.agent.adapter === "generic" || target.status !== "running") return;
  const existing = ccStore.sessions.value.find(s => s.terminalId === terminalId && sessionAdapter(s) === target.agent.adapter);
  const id = existing?.sessionId ?? await ccStore.attachTerminal(terminalId, directory, false);
  if (!id || directory !== currentDirectory.value || remoteSession.activeTerminal.value?.terminalId !== terminalId) return;
  const item = ccStore.sessionById(id);
  if (!item || sessionAdapter(item) !== target.agent.adapter) return;
  if (effectiveNarrow.value && rightDrawerOpen.value && !(await closeRightDrawer())) return;
  inspectorMaximized.value = false;
  await selectProjectSession(item.project || directory, tuiFileKey(sessionAdapter(item), id));
});
const availableActions = computed(() => availableSlashActions(isGuidePreview.value));
const sessionSlashActions = computed(() => availableActions.value.map(({ id, name, title, description, keywords }) => ({
  name, title, description, keywords, run: () => onSearchCommand(id),
})));
provide(agentScopeKey, {
  kind: "project",
  surface: "harness",
  directory: () => currentDirectory.value || undefined,
  beginHistoryRead: projection.beginAgentHistoryRead,
  beginRename(directory, file) {
    const commit = projection.beginSessionChange(directory, file);
    return name => commit({ name });
  },
  openBrowserInSidebar,
});
provide(sessionLinksKey, useSessionLinks(
  () => (isGuidePreview.value ? undefined : displaySessionFile.value),
  peer => {
    // 会话移除后来往记录里还有它。本机会话打不开时自己会提示，远程会话要先查。
    const tui = parseTuiFileKey(peer.key);
    if (tui && !ccStore.sessions.value.some(item => item.sessionId === tui.sessionId)) toast.warning("找不到这个会话，可能已经移除");
    else onSelectProjectSession(peer.directory, peer.key);
  },
));
provide(stepSessionKey, ({ key }) => {
  const acp = parseAcpTarget(key);
  if (acp) return acp;
  const session = ccStore.sessions.value.find(item => tuiFileKey(sessionAdapter(item), item.sessionId) === key);
  return { waiting: Boolean(session && ccStore.terminalOf(session)?.agent.state === "awaitingHuman") };
});

const { onOpenSessionTerminal, onCloseSessionTerminal } = useSessionTerminals({
  ccStore, remoteSession, selectProjectSession, openCcTerminal,
  isCurrent: (directory, file) => directory === currentDirectory.value && displaySessionFile.value === file,
});

function onOpenSessionTerminalFromDrawer(directory: string, file: string) {
  leftDrawerOpen.value = false;
  void onOpenSessionTerminal(directory, file);
}

function onArchiveProject(directory: string) {
  const status = syncStore.worktreeProjects.value[normalizePath(directory)];
  if (status) syncStore.archiveRequest.value = { bindingId: status.binding.bindingId };
}

// 归档成功：正在看的就是它时先切回主工程，再移出工程列表；主工程的会话列表重读（并入了归档工程的会话）。
async function onWorktreeArchived(result: { localDirectory: string }, parentDirectory: string) {
  const archived = displayProjects.value.find(item => samePath(item.directory, result.localDirectory))?.directory ?? result.localDirectory;
  const parent = displayProjects.value.find(item => samePath(item.directory, parentDirectory))?.directory ?? parentDirectory;
  if (currentDirectory.value === archived) await activateDirectory(parent);
  if (currentDirectory.value !== archived) removeProjectRecord(archived);
  refreshAllProjectSessions();
}

// 左侧对话经工具归档的工作树工程：与归档对话框同样移出工程列表（当前在它上面时先切回主工程）。
watch(() => syncStore.toolArchived.value, async event => {
  if (!event) return;
  syncStore.toolArchived.value = null;
  await onWorktreeArchived(event, event.parentDirectory);
});

// 左侧对话经工具新建的工作树工程：加入工程列表（不切换当前工程），并提示可切过去。
watch(() => syncStore.toolProject.value, async event => {
  if (!event) return;
  syncStore.toolProject.value = null;
  try {
    await workspaceStore.addProject(event.localDirectory, undefined, undefined, event.localDirectory, false);
  } catch {
    // 目录校验失败时只给提示，不加入列表
  }
  toast.info({
    message: `对话已建立工作树工程 ${event.branch ?? projectBaseName(event.localDirectory)}，点此切换过去`,
    duration: 8000,
    showClose: true,
    onClick: () => void activateDirectory(event.localDirectory),
  });
});

// 同步界面经这里切换左侧工作区、打开某个工程的会话（远程终端标签跳到联调会话）、向左侧对话发消息。
const openWorkspaceHook = async (directory: string) => await activateDirectory(directory) === "done";
const openSessionHook = async (directory: string, file: string) => await selectProjectSession(directory, file) === "done";

// 打开着的会话直接发出；没有会话（新对话、看旧会话、还没选内核）时只填进输入框，由主人确认后发（externalKernelDesign §4.2）。
// `local`：要在本机执行，左侧不是本机内核的会话时改填进本机内核的新对话。
async function sendHook(text: string, local = false): Promise<"sent" | "filled" | "declined" | ""> {
  if (!currentDirectory.value || switchingDirectory.value) return "";
  if (local && !isAcpKernel(activeKernel.value)) {
    const kernel = freshLocalKernel();
    const opened = kernel && await navigate({ kind: "newChat", directory: currentDirectory.value, kernel });
    if (opened !== "done") return opened === "cancelled" ? "declined" : "";
  }
  if (activeKernel.value && !viewingOld.value && !isCurrentSessionDraft.value) return (await stageView()?.send(text)) ?? "";
  if (!stageView()) {
    const opened = freshKernel() && await onNewChat();
    if (opened !== "done") return opened === "cancelled" ? "declined" : "";
  }
  if (!stageView()?.fillPrompt(text, { append: true })) return "";
  if (effectiveNarrow.value || centerDockHidden.value) toast.success("已放进对话输入框，确认后发送");
  return "filled";
}
syncStore.hooks.openWorkspace = openWorkspaceHook;
syncStore.hooks.openSession = openSessionHook;
syncStore.hooks.send = sendHook;

// 远程联调（设计 harnessRemoteLinkDesign §9.2）：远端来信由宿主投到联调会话；开启弹窗读当前会话作默认联调会话。
const linkStore = useLinkStore();
const linkHooks: Parameters<typeof linkStore.registerHooks>[0] = {
  // 工作流的子会话不接收联调来信
  currentSession: () => {
    const file = displaySessionFile.value;
    if (!currentDirectory.value || !activeAcpStore.value || railParent.value || !file || !sessionKernel(file)) return null;
    return { directory: currentDirectory.value, file, title: displaySessionName.value };
  },
  // 与左栏点选同一条路：跨工程时等新工程的历史载完再选中
  openSession: openSessionHook,
  openReview: openMirrorReview,
  // 会话可能还没在本页打开过：连上那家内核的事件流，左栏才标出它在运行，也才收得到授权提醒。会话互通的来信也走这里
  delivered: (directory, file, returns) => {
    const acp = parseAcpTarget(file);
    acp?.store.follow(directory, acp.sessionId, Boolean(returns));
  },
};

const unregisterLinkHooks = linkStore.registerHooks(linkHooks);

// 中栏顶栏的「联调」按钮：远程会话所在的终端，以及要联调的绑定（主机没连上且没在联调时缺省，由「连接主机」代替）。
// 远程会话取它所在主机、所在目录的绑定；其余会话取正在联调的，再取右栏所选主机的。
const stageTerminal = computed(() => {
  const terminal = isRemoteTuiKernel(activeKernel.value) ? ccStore.activeTerminal.value : undefined;
  return terminal?.status === "ended" ? undefined : terminal;
});
const linkMirror = computed(() => {
  if (isGuidePreview.value || !currentDirectory.value) return undefined;
  const linkOf = (item: HarnessSyncStatus) => {
    const link = linkStore.links.value[item.binding.bindingId];
    return link?.active ? link : undefined;
  };
  const isRemote = isRemoteTuiKernel(activeKernel.value);
  const hostId = isRemote ? activeQuotaHostId.value : remoteSession.selectedHostId.value;
  const terminal = stageTerminal.value;
  const cwd = isRemote ? terminal?.workDir ?? ccStore.activeSession.value?.cwd ?? "" : "";
  const mirrors = syncStore.forProject(currentDirectory.value).filter(item => !isRemote || item.binding.hostId === hostId);
  // 已经加入联调的终端看那个联调；否则取它所在目录最里层的绑定：工作树另开成工程后有自己的绑定，本机命令要落在那个工程里。
  const around = [...mirrors, ...syncStore.forHost(hostId)]
    .filter(item => pathWithin(cwd, item.binding.remotePath))
    .sort((a, b) => normalizePath(b.binding.remotePath).length - normalizePath(a.binding.remotePath).length);
  const mirror = (terminal && syncStore.forHost(hostId).find(item => linkOf(item)?.settings.terminals.includes(linkTerminalKey(terminal))))
    ?? around[0]
    ?? mirrors.find(linkOf)
    ?? mirrors.find(item => item.binding.hostId === hostId)
    ?? mirrors[0];
  if (!mirror) return undefined;
  const connected = remoteSession.hostStates.value[mirror.binding.hostId]?.status === "connected";
  return connected || linkOf(mirror) ? mirror : undefined;
});

const pendingAcpDrafts = new WeakMap<AcpSessionStore, { directory: string; promise: Promise<void> }>();
watch(currentDirectory, directory => {
  syncStore.workspaceDirectory.value = directory;
  focusMirrorTerminal(directory);
  if (directory && isAcpKernel(activeKernel.value) && pendingProjectAction.value?.kind !== "select" && pendingProjectAction.value?.kind !== "newChat") {
    void prepareAcpDraft(directory);
  }
}, { immediate: true });
// 远程面板点终端标签时据此找到绑定所属的工程（绑定可落在工程子目录里）。
watch(() => displayProjects.value.map(item => item.directory), directories => {
  syncStore.projectDirectories.value = directories;
}, { immediate: true });

const { hasMoreSessionsByDirectory, loadingMoreSessionsByDirectory, onExpandProjectMore, syncAllBoundRemoteHistory } =
  useRemoteHistory({ displayProjects, currentDirectory, isGuidePreview, remoteSession, ccStore, allAcpStores });

// Grok 未登录时可读 Coda 历史，原生登录成功后重新合并列表。
watch(
  () => allAcpStores.flatMap(store => {
    const status = store.status.value;
    return status?.available && (status.authState === "authenticated"
      || (status.authState === "authRequired" && status.capabilities?.grokCodaModels))
      ? [{ store, auth: status.authState }] : [];
  }),
  (ready, previous) => {
    if (isGuidePreview.value && !currentDirectory.value) return;
    for (const { store, auth } of ready) {
      if (previous.some(item => item.store === store && item.auth === auth)) continue;
      if (!isGenericAcpVendor(store.vendor)) {
        for (const project of displayProjects.value) void store.loadDirectorySessions(project.directory);
      }
      if (auth === "authenticated" && activeKernel.value === store.kernel && currentDirectory.value && !store.activeSessionId.value && pendingProjectAction.value?.kind !== "select") {
        void prepareAcpDraft(currentDirectory.value, store);
      }
    }
  },
);

const titleEditable = computed(() => Boolean(
  currentDirectory.value && displaySessionFile.value && !railParent.value && canRenameSession(displaySessionFile.value),
));

async function startTitleEdit() {
  if (!titleEditable.value) return;
  titleDraft.value = displaySessionName.value;
  editingTitle.value = true;
  await nextTick();
  titleInputRef.value?.select?.();
}

function commitTitleEdit(event: Event) {
  if (!editingTitle.value || (event instanceof KeyboardEvent && event.isComposing)) return;
  const value = titleDraft.value.trim();
  if (value && value !== displaySessionName.value && displaySessionFile.value && titleEditable.value) {
    void onRenameProjectSession(currentDirectory.value, displaySessionFile.value, value);
  }
  editingTitle.value = false;
}

function selectSubAgentFromPopover(file: string) {
  subAgentsVisible.value = false;
  onSelectSession(file);
}

// 与会话里子代理小块同一套状态图标；进行中没有图标，画呼吸光点。
const subAgentMarks: Record<AgentSubAgent["status"], { label: string; icon?: Component }> = {
  running: { label: "进行中" },
  completed: { label: "已完成", icon: IconCheck },
  error: { label: "失败", icon: IconAlertCircle },
  limited: { label: "达到限制", icon: IconPlayerStop },
  cancelled: { label: "已取消", icon: IconPlayerStop },
  inputRequired: { label: "等待补充", icon: IconClock },
};

function forkSourceTitle(item: AgentSubAgent): string {
  if (!item.forkedFrom) return "分叉自当前对话上下文";
  return item.forkedFrom.leafId
    ? `来源文件 ${item.forkedFrom.file} · 节点 ${item.forkedFrom.leafId}`
    : `来源文件 ${item.forkedFrom.file}`;
}

function reusableAcpDraft(store: AcpSessionStore, directory: string) {
  const candidates = Object.values(store.openSessions);
  const selected = store.activeSession.value;
  if ((store.vendor === "grok" || store.vendor === "claude") && selected) candidates.unshift(selected);
  // 登录卡完成原生登录时没有选中会话，不能把未发送的 Coda 草稿接到原生入口。
  const nativeOnly = (store.vendor === "grok" || store.vendor === "claude") && !store.activeSessionId.value && store.status.value?.authState === "authenticated";
  return candidates.find(item =>
    (!nativeOnly || !item.router) && item.directory === directory && store.isDraft(item.sessionId)
    && !item.messages.length && !item.running,
  );
}

async function prepareAcpDraft(directory: string, store: AcpSessionStore | null = activeAcpStore.value) {
  if (!directory || !store || store.disposed.value) return;
  const inflight = pendingAcpDrafts.get(store);
  if (inflight && inflight.directory === directory) {
    await inflight.promise;
    return;
  }
  const task = (async () => {
    const reusable = reusableAcpDraft(store, directory);
    if (reusable) {
      if (isGenericAcpVendor(store.vendor)) {
        await store.openSession(directory, reusable.sessionId, { draft: true });
        if (store.openSessions[reusable.sessionId] || activeAcpStore.value !== store || currentDirectory.value !== directory) return;
      } else {
        if (store.vendor === "codex") await store.openSession(directory, reusable.sessionId, { draft: true });
        else store.selectSession(reusable.sessionId);
        return;
      }
    }
    store.clearActiveDraft();
    // 版本不在支持表内的 dsh 不启动，中栏停在版本引导卡。
    if (store.versionBlocked.value) return;
    const status = (!store.status.value?.connected || store.status.value.authState === "unknown")
      ? await store.refreshStatus(true)
      : store.status.value;
    if (currentDirectory.value !== directory || activeAcpStore.value !== store || store.activeSessionId.value) return;
    if (status?.available && status.authState === "authenticated" && !store.versionBlocked.value) {
      await store.createSession(directory);
    }
  })();
  const entry = { directory, promise: task };
  pendingAcpDrafts.set(store, entry);
  try {
    await task;
  } finally {
    if (pendingAcpDrafts.get(store) === entry) pendingAcpDrafts.delete(store);
  }
}

function updatePending(target: ExternalKernel) {
  return target.startsWith("acp:") && kernelUpdateIds?.value.includes(target.slice(4));
}

function kernelSwitchTitle(target: ExternalKernel): string {
  const title = kernelStatusTitle(target);
  return updatePending(target) ? `${title} · 本机内核有更新` : title;
}

function kernelStatusTitle(target: ExternalKernel): string {
  if (target === "acp:agy" && acpAuthRequired.value) {
    return "本机已检测到 agy，尚未登录官方 Antigravity 账号（点击查看登录引导）";
  }
  if (target === "acp:codex" && codexAuthRequired.value) {
    return "本机已检测到 codex，尚未登录 Codex 账号（点击查看登录引导或启用 Coda 模型）";
  }
  const family = kernelFamily(target);
  if (isGenericAcpVendor(family)) return `${kernelLabel(family)}（本机 ACP）`;
  const label = target === "tui:codex" ? "远程 Codex" : target === "acp:agy"
    ? "官方 Antigravity (本机 ACP)"
    : target === "acp:claude" ? kernelLabels.claude
    : target === "acp:dsh" || target === "acp:grok"
      ? `${target === "acp:grok" ? kernelLabels.grok : kernelLabels.dsh}（本机）`
      : target === "acp:codex"
        ? "Codex（本机）"
        : target === "tui:agy"
          ? "远程 Antigravity (TUI)"
          : "远程 Claude Code";
  if (activeKernel.value === target) return `当前会话使用 ${label} 内核`;
  return isCurrentSessionDraft.value ? `切换到 ${label} 内核` : `切换到 ${label} 内核并新建对话`;
}

function onKernelMenu(command: ExternalKernel | "manage") {
  if (command === "manage") openSettingsPanel("kernels");
  else selectKernel(command);
}

const otherLocation = computed<ExternalKernel | undefined>(() => {
  if (!isCurrentSessionDraft.value) return;
  switch (activeKernel.value) {
    case "acp:agy": return "tui:agy";
    case "tui:agy": return "acp:agy";
    case "acp:codex": return "tui:codex";
    case "tui:codex": return "acp:codex";
    case "acp:claude": return chooserFamilies.value.includes("claudeCode") ? "tui:claudeCode" : undefined;
    case "tui:claudeCode": return chooserFamilies.value.includes("claude") ? "acp:claude" : undefined;
  }
});

function switchLocation() {
  const target = otherLocation.value;
  if (!target || switchingDirectory.value) return;
  if (target === "acp:codex" || target === "tui:codex") preferredCodexKernel.value = target;
  else if (target === "acp:agy" || target === "tui:agy") preferredAgyKernel.value = target;
  selectKernel(target);
}

function selectKernel(target: ExternalKernel) {
  if (switchingDirectory.value) return;
  if (activeKernel.value === target) return;
  activeKernel.value = target;
  if (isRemoteTuiKernel(target)) {
    ccStore.clearActive();
    remoteSession.start();
  } else if (currentDirectory.value) void prepareAcpDraft(currentDirectory.value);
}

function focusActiveInput() {
  stageView()?.focusInput();
}

function onNewChat() {
  return navigate({ kind: "newChat", directory: currentDirectory.value });
}

// `kernel` 为空：还不知道用哪个内核，停在选择页。
async function createChat(kernel: ExternalKernel | null, signal: AbortSignal): Promise<NavigationResult> {
  if (effectiveNarrow.value && rightDrawerOpen.value && !(await closeRightDrawer())) return "cancelled";
  if (signal.aborted) return "cancelled";
  searchModalVisible.value = false;
  leftDrawerOpen.value = false;
  subAgentsVisible.value = false;
  editingTitle.value = false;
  if (!effectiveNarrow.value && inspectorMaximized.value && !maximizedChatOpen.value) {
    maximizedChatOpen.value = true;
  }
  const directory = currentDirectory.value;
  activeKernel.value = kernel;
  if (isAcpKernel(kernel)) {
    await prepareAcpDraft(directory);
  } else if (isRemoteTuiKernel(kernel)) {
    ccStore.clearActive();
    remoteSession.start();
  }
  await nextTick();
  if (signal.aborted || currentDirectory.value !== directory || activeKernel.value !== kernel) return "cancelled";
  if (isPageActive()) focusActiveInput();
  return "done";
}

function onNewChatFromDrawer() {
  leftDrawerOpen.value = false;
  void onNewChat();
}

function onNewChatInProject(directory: string) {
  if (directory === currentDirectory.value) expandedProjects.add(primaryOf(directory));
  void navigate({ kind: "newChat", directory });
}

function onNewChatInProjectFromDrawer(directory: string) {
  leftDrawerOpen.value = false;
  onNewChatInProject(directory);
}

function onRefreshSessions() {
  void agentView.value?.loadHistory?.(false);
  void ccStore.load();
  refreshAllProjectSessions();
  syncAllBoundRemoteHistory(true);
  const acpDir = currentDirectory.value || displayProjects.value[0]?.directory;
  if (acpDir) {
    const inList = displayProjects.value.some(item => item.directory === acpDir);
    for (const store of allAcpStores) {
      if (!inList || store.status.value?.authState === "unknown") {
        void store.loadDirectorySessions(acpDir, { allowUnknown: true });
      }
    }
  }
}

function onSelectSession(file: string) {
  void selectProjectSession(currentDirectory.value, file);
}

function backToParent() {
  if (switchingDirectory.value || !railParent.value) return;
  if (viewedParent.value) agentView.value?.backToParent?.();
  else onSelectSession(railParent.value);
}

async function selectSession(file: string, signal: AbortSignal): Promise<NavigationResult> {
  const tui = parseTuiFileKey(file);
  const acp = parseAcpTarget(file);
  if (tui) {
    activeKernel.value = `tui:${tui.adapter}`;
    ccStore.select(tui.sessionId);
    remoteSession.start();
  } else if (acp) {
    activeKernel.value = acp.kernel;
    // 打开历史会话会替换内核当前的选择。切回草稿目录时不能复用先前失效的选择请求。
    pendingAcpDrafts.delete(acp.store);
    if (!await acp.store.openSession(currentDirectory.value, acp.sessionId)) return "failed";
  } else {
    // 以前的 Coda 会话先读出来再换过去，读不到就留在原处。
    await agentView.value?.selectConversation?.(file);
    await nextTick();
    if (signal.aborted) return "cancelled";
    if (agentState.sessionFile !== file) return "failed";
    activeKernel.value = "codacli";
  }
  await nextTick();
  if (signal.aborted) return "cancelled";
  if (displaySessionFile.value !== file) return "failed";
  if (tui) ccViewRef.value?.scrollToBottom?.();
  if (acp) acpViewRef.value?.scrollToBottom?.();
  return "done";
}

function onSelectSessionFromDrawer(file: string) {
  leftDrawerOpen.value = false;
  onSelectSession(file);
}

function onSelectProjectSession(directory: string, file: string) {
  void selectProjectSession(directory, file);
}

function selectProjectSession(directory: string, file: string) {
  return file ? navigate({ kind: "select", directory, file }) : Promise.resolve("failed" as const);
}

function onSelectProjectSessionFromDrawer(directory: string, file: string) {
  leftDrawerOpen.value = false;
  onSelectProjectSession(directory, file);
}

const { canRenameSession, onRenameProjectSession, onArchiveProjectSession, onRemoveProjectSession, forgetSessions } =
  useSessionActions({ currentDirectory, isGuidePreview, agentView, ccStore, preferences, projection, onSelectSession });

function onTogglePinProject(directory: string) {
  if (!directory) return;
  const exists = pinnedProjects.value.includes(directory);
  const next = exists
    ? pinnedProjects.value.filter(item => item !== directory)
    : [directory, ...pinnedProjects.value];
  pinnedProjects.value = next;
  saveStringArray(pinnedProjectsStorageKey, next);
}

function onReorderProject(dragDirectory: string, targetDirectory: string, position: "before" | "after") {
  if (!dragDirectory || !targetDirectory || dragDirectory === targetDirectory) return;
  const baseOrder = stableProjectOrder.value.length
    ? [...stableProjectOrder.value]
    : displayProjects.value.map(item => item.directory);
  const filtered = baseOrder.filter(dir => dir !== dragDirectory);
  const targetIdx = filtered.indexOf(targetDirectory);
  if (targetIdx < 0) return;
  const insertAt = position === "before" ? targetIdx : targetIdx + 1;
  filtered.splice(insertAt, 0, dragDirectory);
  stableProjectOrder.value = filtered;
  saveStringArray(projectOrderStorageKey, filtered);
}

function clearActiveRecent(directory: string) {
  if (activeRecentDirectory.value === directory) activeRecentDirectory.value = null;
}

function exitPage() {
  if (isStandaloneApp) return;
  void exitHarness();
}

async function confirmProjectSwitch(): Promise<boolean> {
  if (!rightInspectorRef.value?.isDirty()) return true;
  const confirmed = await confirmDialog
    .confirm("右侧文件编辑器存在未保存修改，切换工程将放弃这些修改，是否继续？", "切换工程", {
      type: "warning",
      confirmButtonText: "放弃修改并切换",
      cancelButtonText: "取消",
    })
    .catch(() => null);
  return Boolean(confirmed);
}

function activateDirectory(directory: string, silent = false) {
  return navigate({ kind: "open", directory, silent });
}

function enterFreshKernel() {
  const kernel = freshKernel();
  activeKernel.value = kernel;
  if (isRemoteTuiKernel(kernel)) {
    ccStore.clearActive();
    remoteSession.start();
  }
}

async function openDirectory(directory: string, silent: boolean, signal: AbortSignal, fresh: boolean): Promise<NavigationResult> {
  // 校验期间右栏仍可编辑。新增修改会撤销这一次切换，避免沿用之前的放弃确认。
  const edited = new AbortController();
  const stop = watch(() => rightInspectorRef.value?.dirtyRevision(), revision => {
    if (revision) edited.abort();
  }, { flush: "sync" });
  try {
    const opened = await workspaceStore.addProject(directory, undefined, AbortSignal.any([signal, edited.signal]));
    if (signal.aborted || edited.signal.aborted) return "cancelled";
    expandedProjects.add(opened.project.primaryDirectory ?? opened.project.directory);
    // 先换内核再换工程：外部内核的草稿由工程变化时统一准备。
    if (fresh && opened.project.directory !== currentDirectory.value) enterFreshKernel();
    currentDirectory.value = opened.project.directory;
    return "done";
  } catch (error) {
    if (signal.aborted) return "cancelled";
    if (edited.signal.aborted) {
      toast.info("右侧文件有新的修改，已取消切换");
      return "cancelled";
    }
    if (!silent) throw error;
    currentDirectory.value = "";
    return "failed";
  } finally {
    stop();
  }
}

async function runProjectAction(action: ProjectAction, signal: AbortSignal): Promise<NavigationResult> {
  if (action.kind === "edit") return updateProject(action, signal);
  if (action.kind === "remove") return removeProject(action.directory, signal);
  // 使用宿主目录原值，避免把 Unix 文件名中的反斜杠当成路径分隔符。
  const switching = action.directory !== currentDirectory.value;
  if (switching || action.kind === "open") {
    const silent = action.kind === "open" && action.silent;
    if (switching && !silent && !(await confirmProjectSwitch())) return "cancelled";
    if (signal.aborted) return "cancelled";
    if (action.kind === "select") {
      const acp = parseAcpTarget(action.file);
      if (acp) void acp.store.prefetchSession(action.directory, acp.sessionId);
    }
    const result = await openDirectory(action.directory, silent, signal, action.kind === "open");
    if (action.kind === "open" || result !== "done") return result;
  }
  if (signal.aborted) return "cancelled";
  if (action.kind !== "select") return createChat(action.kernel ?? freshKernel(), signal);
  if (!isAcpFileKey(action.file) && !parseTuiFileKey(action.file)) {
    const directory = currentDirectory.value;
    await waitForHistory(signal, agentState);
    if (signal.aborted || currentDirectory.value !== directory) return "cancelled";
  }
  return selectSession(action.file, signal);
}

// 更新先征求同意，其他窗口确认期间的输入变化会撤销本轮同意。日常离开不复用更新的确认。
const updateApproval = ref<string>();
// 合成字符串再比较，会话列表刷新等无关变化不撤销同意。
const acpUnfinished = computed(() => allAcpStores.map(store => Object.values(store.unfinished.value).join()).join("|"));
watch(
  () => updateApproval.value && [
    rightInspectorRef.value?.dirtyRevision(), ccViewRef.value?.draftRevision,
    ccStore.unsent, ccStore.drafts, ccStore.sendingKeys,
    acpUnfinished.value, acpViewRef.value?.draftRevision,
  ],
  (current, previous) => {
    if (current && previous) updateApproval.value = undefined;
  },
  { deep: true, flush: "sync" },
);
async function leaveGuard(update?: { id: string; commit: boolean }, signal?: AbortSignal): Promise<boolean> {
  if (update?.commit) {
    if (signal?.aborted || pendingLeaveConfirm || updateApproval.value !== update.id) return false;
  } else {
    updateApproval.value = undefined;
    if (update) updateApproval.value = update.id;
    if (!(await confirmLeave(Boolean(update))) || signal?.aborted) {
      updateApproval.value = undefined;
      return false;
    }
    if (update) return updateApproval.value === update.id;
  }
  updateApproval.value = undefined;
  return true;
}

let pendingLeaveConfirm: Promise<boolean> | null = null;
// 当前输入在组件内，切走的草稿、待取回消息与发送中的请求由本页共用的终端 store 保管。
// 外部内核由后端运行：更新重启会中断它们，只离开页面时在后台继续。
async function confirmLeave(updating: boolean): Promise<boolean> {
  if (pendingLeaveConfirm) return pendingLeaveConfirm;
  const dirty = Boolean(rightInspectorRef.value?.isDirty());
  const drafts = ccStore.unsent.size || ccStore.drafts.size || ccStore.sendingKeys.size || ccViewRef.value?.hasDraft();
  const kernelsWith = (match: (store: AcpSessionStore) => unknown) =>
    allAcpStores.filter(match).map(store => store.label).join("、");
  const acpRunning = kernelsWith(store => store.unfinished.value.running || store.unfinished.value.background);
  const acpQueued = kernelsWith(store => store.unfinished.value.queued);
  const acpDrafts = kernelsWith(store => store.unfinished.value.drafts || (store === activeAcpStore.value && acpViewRef.value?.hasDraft()));
  if (!dirty && !drafts && !acpRunning && !acpQueued && !acpDrafts) return true;
  const message = [
    dirty && "右侧文件编辑器中未保存的修改将丢失。",
    drafts && "远程终端中未发送、待取回或正在发送的草稿不会保留。",
    acpDrafts && `${acpDrafts} 输入框中未发送的草稿不会保留。`,
    acpQueued && `${acpQueued} 排队中的消息不会发出。`,
    acpRunning && `${acpRunning} 仍有回合或后台任务在运行，${updating ? "将被中断" : "离开后会在后台继续"}。`,
    "确定离开 Harness 吗？",
  ].filter(Boolean).join("");
  pendingLeaveConfirm = confirmDialog
    .confirm(message, "离开页面", {
      type: "warning",
      confirmButtonText: dirty || drafts || acpDrafts || acpQueued
        ? "放弃未保存内容并离开"
        : updating ? "中断并离开" : "离开",
      cancelButtonText: "留在当前页",
    })
    .then(() => true, () => false)
    .finally(() => {
      pendingLeaveConfirm = null;
    });
  return pendingLeaveConfirm;
}
if (hasRouter) {
  // 切到其他一级入口时页面留在后台，不必确认。
  onBeforeRouteLeave(async () => staysInBackground?.() || leaveGuard());
  registerLeaveGuard?.(leaveGuard);
  onBeforeUnmount(() => registerLeaveGuard?.(null));
}

function selectProjectDirectory(value: string) {
  if (value && value !== currentDirectory.value) {
    void activateDirectory(value);
  }
}

function onSelectProjectFromDrawer(value: string) {
  leftDrawerOpen.value = false;
  selectProjectDirectory(value);
}

function editProject(directory: string) {
  const group = projectGroups.value.find(item => item.primary.directory === directory);
  if (!group || switchingDirectory.value) return;
  editingProject.value = { name: group.primary.name, directories: group.folders.map(item => item.directory) };
}

async function saveProjectSettings(next: HarnessProjectSettings) {
  const original = editingProject.value;
  if (!original) return;
  const result = await navigate({ kind: "edit", directory: original.directories[0], original, next });
  if (result === "done") editingProject.value = undefined;
}

function changePrimary(directory: string, primary: string, order = stableProjectOrder.value, pinned = pinnedProjects.value) {
  if (directory === primary) return;
  if (expandedProjects.delete(directory)) expandedProjects.add(primary);
  stableProjectOrder.value = order.filter(item => item !== primary)
    .map(item => item === directory ? primary : item);
  saveStringArray(projectOrderStorageKey, stableProjectOrder.value);
  if (pinned.includes(directory)) {
    pinnedProjects.value = pinned.map(item => item === directory ? primary : item);
    saveStringArray(pinnedProjectsStorageKey, pinnedProjects.value);
  }
}

async function updateProject(action: Extract<ProjectAction, { kind: "edit" }>, signal: AbortSignal): Promise<NavigationResult> {
  if (!workspaceStore.prepareProjectUpdate) return "cancelled";
  const { original, next, directory } = action;
  const update = await workspaceStore.prepareProjectUpdate(original, next, signal);
  const current = currentDirectory.value;
  const switchFolder = original.directories.includes(current) && !update.directories.includes(current);
  if (switchFolder && !(await confirmProjectSwitch())) return "cancelled";
  if (signal.aborted || current !== currentDirectory.value) return "cancelled";
  const moves = new Map<string, string>();
  next.origins?.forEach((origin, index) => {
    if (origin && origin !== update.directories[index]) moves.set(origin, update.directories[index]);
  });
  const order = stableProjectOrder.value;
  const pinned = pinnedProjects.value;
  const archived = await update.apply();
  // 宿主已经搬好，等待期间页面切走了也要跟上，不然置顶会留在旧目录名下。
  const primary = update.directories[0];
  changePrimary(directory, primary, order, pinned);
  if (moves.size) {
    preferences.moveHistory(moves, archived);
    for (const [from, to] of moves) {
      for (const store of allAcpStores) store.moveHistory(from, to);
    }
    void ccStore.load();
  }
  if (signal.aborted) return "cancelled";
  if (switchFolder) {
    enterFreshKernel();
    currentDirectory.value = moves.get(current) ?? primary;
  }
  if (update.directories.includes(currentDirectory.value) || update.directories.length > original.directories.length) {
    expandedProjects.add(primary);
  }
  return "done";
}

function removeProjectRecord(directory: string, wholeProject = false) {
  const group = projectGroups.value.find(item => item.primary.directory === directory);
  const removed = wholeProject && group ? group.folders.map(item => item.directory) : [directory];
  workspaceStore.removeProject?.(directory, wholeProject);
  if (!wholeProject && group?.folders[1]) changePrimary(directory, group.folders[1].directory);
  for (const dir of removed) {
    expandedProjects.delete(dir);
    forgetSessions(dir);
    // 输入框切走时才存下草稿，等它存完再清。
    void nextTick(() => forgetNewAcpDrafts(dir));
    clearActiveRecent(dir);
  }
}

function onRemoveProject(directory: string) {
  if (workspaceStore.removeProject) void navigate({ kind: "remove", directory });
}

// 仅移除工程列表记录。切到后继目录仍在本次移除操作内，不再次申请切换。
async function removeProject(directory: string, signal: AbortSignal): Promise<NavigationResult> {
  const group = projectGroups.value.find(item => item.primary.directory === directory);
  if (!group) return "cancelled";
  const name = group.primary.name;
  const isCurrent = directory === primaryOf(currentDirectory.value);
  const dirty = isCurrent && Boolean(rightInspectorRef.value?.isDirty());
  const message = [
    `确定将项目「${name}」从 Coda 移除吗？移除会清除该项目各文件夹中未发送的本机内核新对话草稿和附件，保留远程终端草稿和电脑上的本地文件。`,
    dirty && "当前工程的右侧文件编辑器有未保存修改，移除将放弃这些修改。",
  ].filter(Boolean).join("\n\n");
  const confirmed = await confirmDialog
    .confirm(message, "移除项目", {
      type: "warning",
      confirmButtonText: "移除项目",
      cancelButtonText: "取消",
    })
    .catch(() => null);
  if (!confirmed || signal.aborted) return "cancelled";

  if (directory !== primaryOf(currentDirectory.value)) {
    removeProjectRecord(directory, true);
    return "done";
  }

  const nextProject = projectGroups.value.find(item => item.primary.directory !== directory)?.primary;
  if (nextProject) {
    const result = await openDirectory(nextProject.directory, true, signal, true);
    if (signal.aborted || result === "cancelled") return "cancelled";
    if (primaryOf(currentDirectory.value) === directory) currentDirectory.value = "";
    removeProjectRecord(directory, true);
    return "done";
  }

  for (const store of allAcpStores) store.clearActiveDraft();
  ccStore.clearActive();
  currentDirectory.value = "";
  leftDrawerOpen.value = false;
  removeProjectRecord(directory, true);
  return "done";
}

async function pickProjectDirectory() {
  const chosen = await directoryPickerRef.value?.chooseDirectory();
  if (chosen) await activateDirectory(chosen);
}

function isPageActive(): boolean {
  if (editingProject.value) return false;
  const el = pageRef.value;
  if (!el || el.closest("[inert]") || el.getClientRects().length === 0) return false;
  return appMode.value === "harness";
}

const spaceEditableSelector =
  "input, textarea, select, video, audio, [contenteditable=''], [contenteditable='true'], [role='textbox'], [role='combobox'], [role='slider'], [role='checkbox'], [role='switch'], [role='radio'], [role='menuitem'], [role='option'], .cm-editor, .monaco-editor, .xterm";
const escEditableSelector =
  "input, textarea, select, [contenteditable=''], [contenteditable='true'], [role='textbox'], .cm-editor, .monaco-editor, .xterm";
const spaceKeyboardControlSelector = "button, a[href], summary, [role='tab'], [role='button']";
const activeOverlaySelector =
  ".modalDialogOverlay, .el-overlay-dialog, .el-message-box, .dropdownMenuSurface, .popoverSurface, .selectPopper, .mentionOverlay";

function hasVisibleOverlay(): boolean {
  for (const el of document.querySelectorAll<HTMLElement>(activeOverlaySelector)) {
    if (el.getClientRects().length > 0 && getComputedStyle(el).visibility !== "hidden") {
      return true;
    }
  }
  return false;
}

function shouldIgnoreSpaceActivation(event: KeyboardEvent): boolean {
  const target = (event.target instanceof Element ? event.target : document.activeElement) as HTMLElement | null;
  if (target?.closest(spaceEditableSelector)) return true;
  // 鼠标点过侧栏/标签按钮会保留 :focus 但不带 :focus-visible；仅在键盘 Tab 显式聚焦控件时保留空格原生激活。
  const control = target?.closest<HTMLElement>(spaceKeyboardControlSelector);
  if (control?.matches(":focus-visible")) return true;
  return hasVisibleOverlay();
}

function onWindowKeydown(event: KeyboardEvent) {
  if (!hasWorkspace.value || !isPageActive()) return;
  if (
    (event.key === " " || event.code === "Space")
    && !event.defaultPrevented
    && !event.repeat
    && !event.isComposing
    && !event.metaKey
    && !event.ctrlKey
    && !event.altKey
    && !event.shiftKey
    && Boolean(currentDirectory.value)
    && !searchModalVisible.value
    && !settingsVisible.value
    && !subAgentsVisible.value
    && !editingTitle.value
    && !leftDrawerOpen.value
    && !rightDrawerOpen.value
    && !shouldIgnoreSpaceActivation(event)
  ) {
    event.preventDefault();
    if (!effectiveNarrow.value && inspectorMaximized.value && !maximizedChatOpen.value) {
      maximizedChatOpen.value = true;
      void nextTick(focusActiveInput);
    } else {
      focusActiveInput();
    }
    return;
  }
  if (event.key !== "Escape") return;
  if (
    event.defaultPrevented
    || event.isComposing
    || searchModalVisible.value
    || settingsVisible.value
    || hasVisibleOverlay()
  ) {
    return;
  }
  if (inspectorMaximized.value && maximizedChatOpen.value) {
    maximizedChatOpen.value = false;
    return;
  }
  if (rightDrawerOpen.value) {
    const target = (event.target instanceof Element ? event.target : document.activeElement) as Element | null;
    if (target?.closest(escEditableSelector)) return;
    void closeRightDrawer();
    return;
  }
  if (leftDrawerOpen.value) {
    leftDrawerOpen.value = false;
  }
}

watch(agentVisible, visible => {
  if (!visible) {
    agentVisible.value = true;
    if (!isStandaloneApp) exitPage();
  }
});

const mountedReady = ref(false);
function applyPulseTarget(target: HarnessPulseTarget) {
  if (target.source === "remote" || target.terminalId || target.hostId) {
    focusRemoteTarget(target);
    return;
  }
  const directory = target.directory || currentDirectory.value;
  const pulseStore = target.source === "acp" || target.requestId ? acpStores[target.vendor ?? "agy"] : null;
  if (target.sessionId && directory) {
    void selectProjectSession(directory, pulseStore ? pulseStore.fileKey(target.sessionId) : target.sessionId);
  } else if (directory && directory !== currentDirectory.value) {
    void activateDirectory(directory);
  } else if (pulseStore) {
    selectKernel(pulseStore.kernel);
  }
  if (inspectorMaximized.value && !maximizedChatOpen.value) maximizedChatOpen.value = true;
}

// 留在后台时不提前切换工程：等真正切到 Harness（导航可能被别的页面取消）再处理。
watch(
  () => (appMode.value !== "harness" ? undefined : pendingDirectory?.value),
  dir => {
    if (!dir) return;
    if (pendingDirectory) pendingDirectory.value = undefined;
    void activateDirectory(dir);
  },
);

watch(
  () => {
    const action = pendingProjectAction.value;
    if (appMode.value !== "harness" || !mountedReady.value || (action?.kind === "open" && action.silent)) return;
    return pendingPulseTarget?.value;
  },
  target => {
    if (!target) return;
    if (pendingPulseTarget) pendingPulseTarget.value = undefined;
    applyPulseTarget(target);
  },
  { immediate: true },
);

let applyingNewsDraftKey = "";
let openingNewsDraft: HarnessNewsDraft | undefined;
let warnedEmptyNewsDraftKey = "";
let warnedLockedNewsDraftKey = "";

watch(
  () => [
    appMode.value === "harness" && mountedReady.value,
    pendingNewsDraft?.value,
    currentDirectory.value,
    switchingDirectory.value,
    activeKernel.value,
    activeAcpStore.value?.status.value?.available,
    activeAcpStore.value?.status.value?.authState,
    activeAcpStore.value?.loadingSession.value,
    acpViewRef.value,
    ccViewRef.value,
  ] as const,
  async ([
    ready,
    draft,
    dir,
    switching,
    kernel,
    acpAvail,
    acpAuth,
    acpLoading,
    acpView,
    ccView,
  ]) => {
    if (!ready || !draft || switching) return;
    const draftKey = draft.requestId ?? draft.prompt;
    if (draft.directory && dir !== draft.directory) {
      // 释放导航时 watcher 可能先于 await 续体运行。失败或取消也只处理一次。
      if (openingNewsDraft === draft) return;
      openingNewsDraft = draft;
      const result = await activateDirectory(draft.directory);
      if (openingNewsDraft === draft) openingNewsDraft = undefined;
      if (pendingNewsDraft?.value === draft) {
        if (result === "done" && draft.directory !== currentDirectory.value) {
          pendingNewsDraft.value = { ...draft, directory: currentDirectory.value };
        } else if (result !== "done" && result !== "busy") {
          pendingNewsDraft.value = undefined;
        }
      }
      return;
    }
    if (!dir) {
      if (warnedEmptyNewsDraftKey !== draftKey) {
        warnedEmptyNewsDraftKey = draftKey;
        toast.info("请先打开一个工程目录，资讯草稿将自动填入输入框");
      }
      return;
    }
    if (inspectorMaximized.value && !maximizedChatOpen.value) {
      maximizedChatOpen.value = true;
    }
    // 正在看以前的 Coda 会话：先开新对话。还没选内核时等主人选好再填。
    if (kernel === "codacli") {
      if (openingNewsDraft === draft) return;
      openingNewsDraft = draft;
      const result = await onNewChat();
      if (openingNewsDraft === draft) openingNewsDraft = undefined;
      // 主人没同意收起右侧面板：这份草稿就此作罢，不反复问。
      if (result !== "done" && result !== "busy" && pendingNewsDraft?.value === draft) pendingNewsDraft.value = undefined;
      return;
    }
    if (!kernel) return;
    const stillCurrent = () => pendingNewsDraft?.value === draft && !switchingDirectory.value && activeKernel.value === kernel && currentDirectory.value === dir;
    if (isAcpKernel(kernel)) {
      if (!acpAvail || (acpAuth === "authRequired" && !((kernel === "acp:grok" || kernel === "acp:claude") && activeAcpStore.value?.activeSession.value?.router)) || acpLoading || !acpView) return;
      if (applyingNewsDraftKey === draftKey) return;
      applyingNewsDraftKey = draftKey;
      try {
        await nextTick();
        if (!stillCurrent()) return;
        if (acpViewRef.value?.fillPrompt(draft.prompt, { append: true })) {
          if (pendingNewsDraft?.value === draft) pendingNewsDraft.value = undefined;
        }
      } finally {
        if (applyingNewsDraftKey === draftKey) applyingNewsDraftKey = "";
      }
      return;
    }
    if (!ccView || applyingNewsDraftKey === draftKey) return;
    applyingNewsDraftKey = draftKey;
    try {
      await nextTick();
      if (!stillCurrent()) return;
      const applied = Boolean(ccViewRef.value?.fillPrompt(draft.prompt, { append: true }));
      if (applied && pendingNewsDraft?.value === draft) {
        pendingNewsDraft.value = undefined;
      } else if (!applied && warnedLockedNewsDraftKey !== draftKey) {
        warnedLockedNewsDraftKey = draftKey;
        toast.warning("当前输入框暂时锁定，请完成当前操作后重试");
      }
    } finally {
      if (applyingNewsDraftKey === draftKey) applyingNewsDraftKey = "";
    }
  },
  { immediate: true },
);

watch(appMode, (mode, prev) => {
  if (mode !== "harness") {
    searchModalVisible.value = false;
    settingsVisible.value = false;
    if (prev === "harness" && pendingNewsDraft?.value) {
      pendingNewsDraft.value = undefined;
    }
  }
});

watch(() => [activeKernel.value, displaySessionFile.value, viewedParent.value], () => {
  editingTitle.value = false;
  subAgentsVisible.value = false;
});

useMenuCommand("settings", () => {
  if (isPageActive()) settingsVisible.value = true;
});

useMenuCommand("new", () => {
  if (!isPageActive() || settingsVisible.value) return;
  if (currentDirectory.value) {
    void onNewChat();
  } else {
    void pickProjectDirectory();
  }
});

useMenuCommand("toggleSidebar", () => {
  if (hasWorkspace.value && isPageActive()) onSearchCommand("toggleLeft");
});

// 应用快捷键（宿主统一识别，键位在「设置 → 通用 → 快捷键 → Coda Harness」可改）：只在 Harness 前台且已有工程或示例页时响应。
function useHarnessShortcut(command: AppShortcutId, handler: () => void) {
  useMenuCommand(command, () => {
    if (hasWorkspace.value && isPageActive()) handler();
  });
}

// 右栏当前是否展开在某一页：再按同一面板的快捷键就收起（对齐 Claude Desktop 的面板开关）。
function rightShowing(tab: HarnessInspectorTab) {
  return inspectorTab.value === tab && (effectiveNarrow.value ? rightDrawerOpen.value : !rightCollapsed.value);
}

// 按左栏顺序（置顶在前）在当前工程的会话间切换；新对话草稿时下一个从第一条开始。
function stepSession(offset: 1 | -1) {
  const directory = currentDirectory.value;
  if (!directory) return;
  const pinned = pinnedSessions.value[directory] ?? [];
  const list = (displaySessionsByDirectory.value[directory] ?? displayHistory.value)
    .filter(item => !item.archived)
    .sort((a, b) => (pinned.includes(a.file) ? pinned.indexOf(a.file) : pinned.length) - (pinned.includes(b.file) ? pinned.indexOf(b.file) : pinned.length));
  if (!list.length) return;
  const activeFile = railParent.value || displaySessionFile.value;
  const index = list.findIndex(item => item.file === activeFile);
  const next = list[index < 0 ? (offset > 0 ? 0 : list.length - 1) : (index + offset + list.length) % list.length];
  if (next && next.file !== activeFile) onSelectSession(next.file);
}

useHarnessShortcut("harness.search", () => { searchModalVisible.value = !searchModalVisible.value; });
useHarnessShortcut("harness.nextSession", () => stepSession(1));
useHarnessShortcut("harness.prevSession", () => stepSession(-1));
useHarnessShortcut("harness.toggleDiff", () => rightShowing("git") ? collapseRight() : openGitInspector());
useHarnessShortcut("harness.toggleTerminal", () => rightShowing("remote") ? collapseRight() : onSearchCommand("tabRemote"));
// 收起时连放大态一并还原（collapseRight），免得右栏收起后仍铺满。
useHarnessShortcut("harness.toggleRight", toggleRightSidebar);
useHarnessShortcut("harness.toggleMaximize", () => onSearchCommand("toggleMaximize"));
useHarnessShortcut("harness.tabFiles", () => onSearchCommand("tabFiles"));
useHarnessShortcut("harness.tabMemory", () => onSearchCommand("tabMemory"));
useHarnessShortcut("harness.tabRemoteFiles", () => onSearchCommand("tabRemoteFiles"));
useHarnessShortcut("harness.toggleSwap", () => onSearchCommand("toggleSwap"));
useHarnessShortcut("harness.resumeChat", () => onSearchCommand("resumeChat"));
useHarnessShortcut("harness.refreshSessions", () => onSearchCommand("refreshSessions"));
useHarnessShortcut("harness.pickDirectory", () => onSearchCommand("pickDirectory"));

onMounted(() => {
  window.addEventListener("keydown", onWindowKeydown);
  if (pageRef.value) disposeScrollReveal = installScrollReveal(pageRef.value);
  if (!isGuidePreview.value) {
    void Promise.allSettled([refreshKernels(), remoteSession.refresh()]).then(() => { probing.value = false; });
  }
  const initialPulse = pendingPulseTarget?.value;
  const initialPulseHasOtherLocalDir = Boolean(
    initialPulse
    && initialPulse.source !== "remote"
    && !initialPulse.terminalId
    && !initialPulse.hostId
    && initialPulse.directory
    && initialPulse.directory !== currentDirectory.value,
  );
  const initialDraftHasOtherDir = Boolean(
    pendingNewsDraft?.value?.directory
    && pendingNewsDraft.value.directory !== currentDirectory.value,
  );
  if (initialPulseHasOtherLocalDir || initialDraftHasOtherDir) {
    expandedProjects.clear();
  } else if (currentDirectory.value) {
    void activateDirectory(currentDirectory.value, true);
  }
  mountedReady.value = true;
});

onBeforeUnmount(() => {
  gitSummaryAbort?.abort();
  gitSummarySeq++;
  if (pendingNewsDraft?.value) {
    pendingNewsDraft.value = undefined;
  }
  // 只清本页登记的钩子，不清之后挂载的页面登记的。
  if (syncStore.hooks.openWorkspace === openWorkspaceHook) syncStore.hooks.openWorkspace = undefined;
  if (syncStore.hooks.openSession === openSessionHook) syncStore.hooks.openSession = undefined;
  if (syncStore.hooks.send === sendHook) syncStore.hooks.send = undefined;
  unregisterLinkHooks();
  disposeRemotePanel();
  refreshSequence += 1;
  for (const store of allAcpStores) store.dispose();
  disposeScrollReveal?.();
  disposeScrollReveal = undefined;
  kernelSwitchObserver?.disconnect();
  kernelSwitchObserver = undefined;
  window.removeEventListener("keydown", onWindowKeydown);
});
</script>

<style lang="scss" scoped>
.harnessPage {
  // 页面外边距：四边统一 12，三栏卡片与顶栏从同一条线起排。只有窗口按钮会压到卡片时顶边才让出标题带：
  // Windows 右上角的最小化 / 最大化 / 关闭（--windowControlsTop）；macOS 没有一级入口导航轨时（独立 App，或 Coda Bot 未显示导航轨）
  // 红黄绿按钮会落在左栏卡片上，此时让出 --windowInsetTop。导航轨在时按钮落在导航轨那一列上方，不占卡片区域。
  // 第三项在导航轨偏移为 0 时取 --windowInsetTop，有偏移时（≥ 1px，放大 100 倍后必为负）夹到 0。
  --harnessTopGutter: max(
    var(--uiSpace12),
    var(--windowControlsTop, 0px),
    clamp(0px, calc(var(--windowInsetTop, 0px) - var(--modeSwitchRailOffset, 0px) * 100), var(--windowInsetTop, 0px))
  );

  position: relative;
  box-sizing: border-box;
  width: 100%;
  height: var(--appHeight, 100dvh);
  overflow: hidden;
  background: var(--uiBgApp);
  color: var(--uiTextPrimary);
  // 紧凑工作档的基准字号。此前由 UI 原语 dense 规则的选择器错误泄漏到本节点而得到同一数值，现改为显式声明，保持现有观感。
  font-size: var(--uiFontLabel);
  line-height: var(--uiLineLabel);

  &.standalone {
    --harnessTopGutter: max(var(--uiSpace12), var(--windowControlsTop, 0px), var(--windowInsetTop, 0px));
  }

  // 三栏与内部滚动容器去掉固定滚动条，仅在用户滚动或拖动滑块时显现（由 scrollReveal.ts 切换内联变量与属性）。
  // 单行水平标签栏与面包屑（tabButtons / tabStrip / breadcrumbs / sessionBar / crumbs）选择器权重更高，仍保持隐藏。
  :deep(*) {
    --harnessScrollbarThumb: transparent;
    --harnessScrollbarThumbHover: transparent;
  }

  :deep(*::-webkit-scrollbar) {
    width: 6px;
    height: 6px;
  }

  :deep(*::-webkit-scrollbar-track),
  :deep(*::-webkit-scrollbar-corner) {
    background-color: transparent;
  }

  :deep(*::-webkit-scrollbar-thumb) {
    border-radius: var(--uiRadiusFull);
    background-color: var(--harnessScrollbarThumb);
  }

  :deep(*::-webkit-scrollbar-thumb:hover),
  :deep(*::-webkit-scrollbar-thumb:active) {
    background-color: var(--harnessScrollbarThumbHover);
  }

  @supports not selector(::-webkit-scrollbar) {
    :deep(*) {
      scrollbar-width: thin;
      scrollbar-color: transparent transparent;
    }

    :deep(*[data-harness-scrolling="1"]) {
      scrollbar-color: var(--uiBorderDefault) transparent;
    }
  }

  // 拖动带只占顶边外边距那一条（不压住卡片）；卡片顶栏的空白处另由各顶栏自身承担拖动。
  > .windowDragRegion {
    height: var(--harnessTopGutter);

    // 抽屉打开时遮罩铺满整页，拖动带提到遮罩之上，顶边仍可拖动窗口。
    &.aboveDrawer { z-index: calc(var(--uiZModeOverlay) + 1); }
  }

  .harnessMarkFallback {
    display: inline-block;
    flex-shrink: 0;
    width: var(--markSize);
    height: var(--markSize);

    .markInk,
    .markSlash {
      fill: none;
      stroke: var(--uiTextPrimary);
      stroke-width: 2;
      stroke-linecap: round;
      stroke-linejoin: round;
    }
    .markSlash {
      stroke: var(--uiBrand);
      stroke-width: 1.9;
    }
  }

  .harnessWorkspace {
    // 中栏与右栏共用一个底板（bgSurface），右栏内嵌圆角分割底板并带轻微明度区隔（--uiBgSplitPlate，含 10-bit / macGlass 适配）。
    --harnessRightPlateBg: var(--uiBgSplitPlate);
    --harnessRightPlateInset: var(--uiSpace6);
    --workspacePadTop: var(--harnessTopGutter);
    --workspacePadRight: var(--uiSpace12);
    --workspacePadBottom: max(var(--uiSpace12), env(safe-area-inset-bottom));
    --workspacePadLeft: max(var(--uiSpace12), var(--modeSwitchRailOffset, 0px));
    --workspaceToggleInset: var(--uiSpace10);
    // 右上角固定按钮组（放大 + 收放）的总宽，贴右的顶栏按它预留；窄屏只有收放一个。
    --workspaceRightTogglesWidth: calc(28px + var(--uiSpace2) + 28px);

    position: relative;
    display: flex;
    box-sizing: border-box;
    width: 100%;
    height: 100%;
    padding:
      var(--workspacePadTop)
      var(--workspacePadRight)
      var(--workspacePadBottom)
      var(--workspacePadLeft);
    overflow: hidden;

    &.standalone {
      --workspacePadLeft: var(--uiSpace12);
    }

    &.narrow {
      --workspaceRightTogglesWidth: 28px;
      --workspacePadRight: var(--uiSpace8);
      --workspacePadBottom: max(var(--uiSpace8), env(safe-area-inset-bottom));
    }

    .workspaceSidebarToggle {
      position: absolute;
      top: calc(var(--workspacePadTop) + var(--workspaceToggleInset));
      z-index: 6;
      display: grid;
      place-items: center;
      width: 28px;
      height: 28px;
      padding: 0;
      border: 0;
      border-radius: var(--uiRadiusFull);
      background: transparent;
      color: var(--uiTextSecondary);
      cursor: pointer;
      -webkit-app-region: no-drag;
      app-region: no-drag;
      -webkit-user-select: none;
      user-select: none;
      transition:
        background-color var(--uiDurationFast) var(--uiEaseStandard),
        color var(--uiDurationFast) var(--uiEaseStandard),
        transform var(--uiDurationInstant) var(--uiEaseStandard);

      &.left {
        left: calc(var(--workspacePadLeft) + var(--workspaceToggleInset));
      }

      &.right {
        right: calc(var(--workspacePadRight) + var(--workspaceToggleInset));
      }

      &.maximize {
        right: calc(var(--workspacePadRight) + var(--workspaceToggleInset) + 28px + var(--uiSpace2));
      }

      &.active { background: var(--uiFillStrong); color: var(--uiTextPrimary); }

      &:hover:not(:disabled) { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
      &:active:not(:disabled) { transform: scale(0.94); }
      &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
      &:disabled { opacity: 0.4; cursor: not-allowed; }

      .sidebarUnreadDot {
        position: absolute;
        top: 4px;
        right: 4px;
        width: 5px;
        height: 5px;
        border-radius: var(--uiRadiusFull);
        background: var(--uiBrand);
        pointer-events: none;
      }
    }

    &.isResizing {
      cursor: col-resize;
      user-select: none;

      // 拖拽期间只改外层 dockWrap 宽度，内层按 100% 同步填满，且禁用面板命中测试避免逐帧 HitTest 与悬停重绘。
      .leftDockWrap,
      .centerDockWrap,
      .rightDockWrap {
        pointer-events: none;
      }

      .leftDockWrap > .dockInner {
        width: 100% !important;
      }

      &:not(.swapped) .rightDockWrap > .dockInner {
        width: 100% !important;
      }

      .workspacePlate,
      .leftDockWrap,
      .rightDockWrap,
      .centerDockWrap,
      .columnResizer,
      .dockInner,
      .centerDockInner,
      .stageTopBar,
      .stageTopBar .kernelSwitcher .kernelSwitchThumb,
      :deep(.inspectorTabs),
      :deep(.panelHeader),
      :deep(.brandTitle),
      :deep(.sessionFold),
      :deep(.messageInput.harnessSurface),
      :deep(.botProgressDock),
      :deep(.harnessProgressDock),
      :deep(.acpPlanDock),
      :deep(.ccTaskDock) {
        transition: none !important;
      }

      // 拖拽列宽期间暂停高开销离屏模糊、装饰光云/扫光动画与多遍排版（对齐 macLiveResizing 原则）。
      :deep(.harnessCardShell),
      :deep([data-stream-markdown="table-controls"]) {
        -webkit-backdrop-filter: none !important;
        backdrop-filter: none !important;
      }

      :deep(.glowField),
      :deep(.glowField *),
      :deep(.progressText),
      :deep(.shimmer),
      :deep(.rowPulse::before),
      :deep(.acpTaskPulse),
      :deep(.timelinePulseDot),
      :deep(.timelinePulseDot::after) {
        animation-play-state: paused !important;
      }

      :deep(p),
      :deep(h1),
      :deep(h2),
      :deep(h3) {
        text-wrap: wrap !important;
      }
    }

    // 左侧工程与会话栏：不设底色卡片，直接承接页面基底（浅/深画布或 macGlass 原生玻璃）。
    .leftDockWrap {
      order: 1;
      display: flex;
      flex: 0 0 auto;
      justify-content: flex-end;
      min-width: 0;
      height: 100%;
      min-height: 0;
      opacity: 1;
      border-radius: 0;
      background: transparent;
      box-shadow: none;
      contain: layout style paint;
      overflow: hidden;
      --railPadX: var(--uiSpace4);
      --railBottomPad: var(--uiSpace2);
      transition:
        width var(--uiDurationFold) var(--uiEaseOutExpo),
        opacity var(--uiDurationBase) var(--uiEaseOutExpo);

      > .dockInner {
        flex: 0 0 auto;
        height: 100%;
        min-height: 0;
        transform: translateX(0);
        transition: transform var(--uiDurationSpringGentle) var(--uiSpringGentle);
      }

      &.isCollapsed {
        width: 0;
        opacity: 0;
        pointer-events: none;
        transition:
          width var(--uiDurationSlow) var(--uiEaseOutExpo),
          opacity var(--uiDurationFast) var(--uiEaseExit);

        > .dockInner {
          transform: translateX(-16px);
          transition: transform var(--uiDurationSlow) var(--uiEaseOutExpo);
        }
      }
    }

    // 中栏与右栏共用一张 16px 圆角底板；中栏直接铺于底板上，右栏在底板内自成圆角分割底板。
    .workspacePlate {
      order: 3;
      display: flex;
      flex: 1 1 0%;
      min-width: 0;
      height: 100%;
      min-height: 0;
      border-radius: var(--uiRadiusMd);
      background: var(--uiBgSurface);
      box-shadow: none;
      contain: layout style paint;
      overflow: hidden;
    }

    .rightDockWrap {
      order: 3;
      display: flex;
      flex: 0 0 auto;
      justify-content: flex-start;
      box-sizing: border-box;
      min-width: 0;
      height: 100%;
      min-height: 0;
      padding: var(--harnessRightPlateInset) var(--harnessRightPlateInset) var(--harnessRightPlateInset) 0;
      opacity: 1;
      contain: layout style paint;
      overflow: hidden;
      --harnessPanelHeaderHeight: var(--uiControlMd);
      transition:
        width var(--uiDurationFold) var(--uiEaseOutExpo),
        padding var(--uiDurationFold) var(--uiEaseOutExpo),
        opacity var(--uiDurationBase) var(--uiEaseOutExpo);

      > .dockInner {
        flex: 0 0 auto;
        height: 100%;
        min-height: 0;
        border-radius: var(--uiRadiusControl);
        background: var(--harnessRightPlateBg);
        box-shadow: none;
        overflow: hidden;
        transform: translateX(0);
        transition: transform var(--uiDurationSpringGentle) var(--uiSpringGentle);
      }

      &.isCollapsed {
        width: 0;
        padding-right: 0;
        opacity: 0;
        pointer-events: none;
        transition:
          width var(--uiDurationSlow) var(--uiEaseOutExpo),
          padding var(--uiDurationSlow) var(--uiEaseOutExpo),
          opacity var(--uiDurationFast) var(--uiEaseExit);

        > .dockInner {
          transform: translateX(16px);
          transition: transform var(--uiDurationSlow) var(--uiEaseOutExpo);
        }
      }
    }

    .columnResizer {
      position: relative;
      z-index: 4;
      flex-shrink: 0;
      width: var(--uiSpace12);
      height: 100%;
      opacity: 1;
      overflow: hidden;
      background: transparent;
      cursor: col-resize;
      touch-action: none;
      user-select: none;
      transition:
        width var(--uiDurationFold) var(--uiEaseOutExpo),
        opacity var(--uiDurationBase) var(--uiEaseOutExpo);

      &.left { order: 2; }
      &.right { order: 2; }

      &.isCollapsed {
        width: 0;
        opacity: 0;
        pointer-events: none;
        transition:
          width var(--uiDurationSlow) var(--uiEaseOutExpo),
          opacity var(--uiDurationFast) var(--uiEaseExit);
      }

      &::after {
        content: "";
        position: absolute;
        top: 50%;
        left: 50%;
        width: 3px;
        height: 36px;
        border-radius: var(--uiRadiusFull);
        background: var(--uiBorderControl);
        transform: translate(-50%, -50%) scaleY(0.75);
        opacity: 0;
        pointer-events: none;
        transition:
          opacity var(--uiDurationFast) var(--uiEaseStandard),
          transform var(--uiDurationFast) var(--uiEaseStandard),
          background-color var(--uiDurationFast) var(--uiEaseStandard);
      }

      &:hover::after {
        opacity: 0.72;
        transform: translate(-50%, -50%) scaleY(1);
      }

      &.active::after,
      &:focus-visible::after {
        opacity: 1;
        transform: translate(-50%, -50%) scaleY(1.15);
        background: var(--uiAccent);
      }

      &:focus-visible { outline: none; }
    }

    .centerDockWrap {
      order: 1;
      display: flex;
      flex-direction: column;
      flex: 1 1 0%;
      min-width: 0;
      height: 100%;
      min-height: 0;
      background: transparent;
      contain: layout style paint;

      > .centerDockInner {
        display: flex;
        flex-direction: column;
        flex: 1 1 auto;
        width: 100%;
        min-width: 0;
        height: 100%;
        min-height: 0;
      }

      .stageTopBar {
        display: flex;
        align-items: center;
        justify-content: space-between;
        gap: var(--uiSpace8);
        flex-shrink: 0;
        box-sizing: border-box;
        height: 44px;
        padding: var(--uiSpace4) var(--uiSpace12) 0 var(--uiSpace12);
        -webkit-user-select: none;
        user-select: none;
        container-type: inline-size;
        transition:
          padding-left var(--uiDurationFold) var(--uiEaseOutExpo),
          padding-right var(--uiDurationFold) var(--uiEaseOutExpo);

        &.reserveLeft {
          padding-left: calc(var(--workspaceToggleInset) + 28px + var(--uiSpace6));
        }

        &.reserveRight {
          padding-right: calc(var(--workspaceToggleInset) + var(--workspaceRightTogglesWidth) + var(--uiSpace6));
        }

        .barLeft,
        .barRight {
          display: flex;
          align-items: center;
          gap: var(--uiSpace6);
          min-width: 0;
        }

        // 顶栏变窄时两侧都让：右侧的分支名先截断，左侧至少留 140px，再窄随顶栏减到 0，放不下的裁掉，不会压到右侧的按钮下面。
        // 撑满栏高，聚焦时的底板不被上下裁掉。
        .barLeft {
          flex: 1;
          align-self: stretch;
          min-width: clamp(0px, 100cqi - 402px, 140px);
          overflow: hidden;
        }

        // 越窄越先保会话标题：工程名让给标题；不足 480px 时各胶囊只留图标或数字，内核切换条只留当前内核；再窄收起镜像标签（状态点在「远程」按钮上也有）；
        // 分屏里最窄时收起额度。
        @container (max-width: 620px) {
          .barLeft.titled .stageProjectPill { display: none; }
        }

        @container (max-width: 480px) {
          .barRight { gap: var(--uiSpace4); }
        }

        @container (max-width: 400px) {
          .barLeft.titled .mirrorTag { display: none; }
        }

        @container (max-width: 290px) {
          .accountQuotaWrap { display: none; }
        }

        .stageProjectPill {
          display: inline-flex;
          align-items: center;
          gap: var(--uiSpace4);
          flex-shrink: 1;
          min-width: 56px;
          max-width: 160px;
          height: 24px;
          padding: 0 var(--uiSpace8);
          border-radius: var(--uiRadiusFull);
          background: var(--uiFillSubtle);
          color: var(--uiTextSecondary);
          font-size: var(--uiFontCaption);
          font-weight: 500;

          svg {
            flex-shrink: 0;
          }

          span {
            overflow: hidden;
            text-overflow: ellipsis;
            white-space: nowrap;
          }
        }

        .stageTitleInput {
          max-width: 320px;
          flex: 1;
          min-width: 0;
        }

        .stageTitle {
          overflow: hidden;
          color: var(--uiTextPrimary);
          font-size: var(--uiFontTitleSm);
          line-height: var(--uiLineTitleSm);
          font-weight: 600;
          letter-spacing: -0.006em;
          text-overflow: ellipsis;
          white-space: nowrap;

          &.editable {
            cursor: text;
            user-select: text;
          }
        }

        .kernelSwitcher {
          position: relative;
          display: inline-flex;
          align-items: center;
          flex-shrink: 0;
          box-sizing: border-box;
          height: 26px;
          padding: 2px;
          gap: 2px;
          border: 0;
          border-radius: var(--uiRadiusFull);
          background: var(--uiFillDefault);

          .kernelSwitchThumb {
            position: absolute;
            top: 2px;
            bottom: 2px;
            left: 0;
            border-radius: var(--uiRadiusFull);
            background: var(--uiSegIndicator);
            box-shadow: none;
            pointer-events: none;
            transition:
              transform var(--uiDurationBase) var(--uiEaseOutExpo),
              width var(--uiDurationBase) var(--uiEaseOutExpo);
          }

          .kernelSwitchBtn {
            position: relative;
            z-index: 1;
            display: inline-flex;
            align-items: center;
            justify-content: center;
            height: 22px;
            padding: 0 var(--uiSpace6);
            border: 0;
            border-radius: var(--uiRadiusFull);
            background: transparent;
            cursor: pointer;

            &:focus-visible {
              outline: none;
              background: var(--uiFocusPlate);
            }

            .kernelLogo {
              opacity: 0.72;
              transition: opacity var(--uiDurationFast) var(--uiEaseStandard);
            }

            &.active .kernelLogo,
            &:hover .kernelLogo,
            &:focus-visible .kernelLogo {
              opacity: 1;
            }
          }

          &:not(.ready) .kernelSwitchBtn.active {
            background: var(--uiSegIndicator);
            box-shadow: none;
          }

          @container (max-width: 480px) { display: none; }
        }

        .kernelFold {
          display: none;
          flex-shrink: 0;

          .kernelFoldCaret { color: var(--uiTextTertiary); }

          @container (max-width: 480px) { display: flex; }
        }

        .barIconBtn {
          display: grid;
          place-items: center;
          flex-shrink: 0;
          width: 28px;
          height: 28px;
          padding: 0;
          border: 0;
          border-radius: var(--uiRadiusFull);
          background: transparent;
          color: var(--uiTextSecondary);
          cursor: pointer;
          transition:
            background-color var(--uiDurationFast) var(--uiEaseStandard),
            color var(--uiDurationFast) var(--uiEaseStandard),
            transform var(--uiDurationInstant) var(--uiEaseStandard);

          &:hover:not(:disabled) { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
          &:active:not(:disabled) { transform: scale(0.94); }
          &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
          &:disabled { opacity: 0.4; cursor: not-allowed; }
          &.active { background: var(--uiFillStrong); color: var(--uiTextPrimary); }
        }

        .barPillBtn {
          display: inline-flex;
          align-items: center;
          gap: var(--uiSpace4);
          flex-shrink: 0;
          height: 26px;
          padding: 0 var(--uiSpace8);
          border: 0;
          border-radius: var(--uiRadiusFull);
          background: var(--uiFillSubtle);
          color: var(--uiTextSecondary);
          font-size: var(--uiFontCaption);
          font-weight: 500;
          cursor: pointer;
          transition:
            background-color var(--uiDurationFast) var(--uiEaseStandard),
            color var(--uiDurationFast) var(--uiEaseStandard);

          &:hover { background: var(--uiFillDefault); color: var(--uiTextPrimary); }
          &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
        }
      }

      .stageMain {
        display: flex;
        flex: 1;
        justify-content: center;
        min-height: 0;
        padding: var(--uiSpace4) 0 0;
        overflow: hidden;

        .piStage {
          display: flex;
          flex: 1 1 auto;
          flex-direction: column;
          width: 100%;
          min-width: 0;
          min-height: 0;
          overflow: hidden;
        }

        .oldSession {
          display: flex;
          flex: 1 1 auto;
          flex-direction: column;
          min-height: 0;
        }

        // 占输入框的位置，与会话正文同宽
        .oldSessionBar {
          display: flex;
          flex-wrap: wrap;
          align-items: center;
          justify-content: space-between;
          gap: var(--uiSpace8) var(--uiSpace16);
          flex-shrink: 0;
          align-self: center;
          box-sizing: border-box;
          width: min(100%, 840px);
          padding: var(--uiSpace12) var(--uiSpace20) var(--uiSpace16);
          color: var(--uiTextSecondary);
          font-size: var(--uiFontBodySm);
        }

        .oldSessionActions {
          display: inline-flex;
          flex-wrap: wrap;
          align-items: center;
          gap: var(--uiSpace6);
        }

        .kernelStage {
          display: flex;
          flex: 1 1 auto;
          align-items: center;
          justify-content: center;
          min-height: 0;
          padding: 0 var(--uiSpace20);
          overflow-y: auto;
          color: var(--uiTextTertiary);
        }
      }
    }

    &.swapped:not(.narrow) {
      .workspacePlate {
        .rightDockWrap {
          order: 1;
          flex: 1 1 0%;
          justify-content: flex-end;
          width: auto;
          padding: var(--harnessRightPlateInset) 0 var(--harnessRightPlateInset) var(--harnessRightPlateInset);
          transition:
            flex-grow var(--uiDurationFold) var(--uiEaseOutExpo),
            padding var(--uiDurationFold) var(--uiEaseOutExpo),
            opacity var(--uiDurationBase) var(--uiEaseOutExpo);

          > .dockInner {
            flex: 1 1 auto;
            width: 100%;
            min-width: 320px;
          }

          &.isCollapsed {
            flex: 0 0 0%;
            width: 0;
            padding-left: 0;
            opacity: 0;
            pointer-events: none;
            transition:
              flex-grow var(--uiDurationSlow) var(--uiEaseOutExpo),
              padding var(--uiDurationSlow) var(--uiEaseOutExpo),
              opacity var(--uiDurationFast) var(--uiEaseExit);

            > .dockInner { transform: translateX(-16px); }
          }
        }

        .centerDockWrap {
          order: 3;
          flex: 1 1 auto;
          transition: flex-grow var(--uiDurationSlow) var(--uiEaseOutExpo);

          &.dockedRight {
            flex: 0 0 auto;
            transition: flex-grow var(--uiDurationFold) var(--uiEaseOutExpo);
          }
        }
      }
    }

    &.maximized:not(.narrow) {
      .workspacePlate {
        .rightDockWrap {
          order: 1;
          flex: 1 1 0%;
          width: auto;
          padding: var(--harnessRightPlateInset);
          opacity: 1;

          > .dockInner {
            flex: 1 1 auto;
            width: 100%;
            min-width: 0;
            transform: none;
          }
        }

        .centerDockWrap {
          display: flex;
          flex-direction: row;
          justify-content: flex-start;
          order: 3;
          flex: 0 0 0px;
          width: 0;
          opacity: 0;
          pointer-events: none;
          overflow: hidden;
          border-radius: 0;
          background: transparent;
          box-shadow: none;
          transition:
            width var(--uiDurationSlow) var(--uiEaseOutExpo),
            flex-basis var(--uiDurationSlow) var(--uiEaseOutExpo),
            opacity var(--uiDurationFast) var(--uiEaseExit);

          > .centerDockInner {
            flex: 0 0 auto;
            width: min(440px, 44cqw);
            transform: translateX(16px);
            transition: transform var(--uiDurationSlow) var(--uiEaseOutExpo);
          }
        }
      }

      &.chatDrawerOpen .workspacePlate .centerDockWrap {
        flex: 0 0 min(440px, 44cqw);
        width: min(440px, 44cqw);
        opacity: 1;
        pointer-events: auto;
        transition:
          width var(--uiDurationFold) var(--uiEaseOutExpo),
          flex-basis var(--uiDurationFold) var(--uiEaseOutExpo),
          opacity var(--uiDurationBase) var(--uiEaseOutExpo);

        > .centerDockInner {
          transform: translateX(0);
          transition: transform var(--uiDurationSpringGentle) var(--uiSpringGentle);
        }
      }
    }

    .drawerBackdrop {
      // 遮罩铺满整页；抽屉与工作区同一套外边距起排，避开窗口按钮与一级入口导航轨。
      position: absolute;
      inset: 0;
      z-index: var(--uiZModeOverlay);
      display: flex;
      box-sizing: border-box;
      padding:
        var(--workspacePadTop)
        var(--workspacePadRight)
        var(--workspacePadBottom)
        var(--workspacePadLeft);
      background: var(--uiScrim);

      &.right { justify-content: flex-end; }

      // 只在放大 / 还原时过渡宽度；进出场期间不写，免得盖掉滑入滑出的 transform 过渡。
      &:not([class*="-active"]) .drawerSheet.right {
        transition: width var(--uiDurationFold) var(--uiEaseOutExpo);
      }

      .drawerSheet {
        height: 100%;
        border-radius: var(--uiRadiusMd);
        // 抽屉压在对话之上，用实色底：macGlass 下 --uiBgSurface 半透明，会透出后面的输入框与顶栏。
        background: var(--uiBgElevated);
        box-shadow: var(--uiShadowModal);
        overflow: hidden;

        &.left { width: min(280px, 100%); }

        &.right {
          width: min(480px, calc(100% - var(--uiSpace32)));

          &.maximized { width: 100%; }
        }
      }
    }
  }

  .harnessPreviewStage {
    display: flex;
    flex: 1;
    flex-direction: column;
    justify-content: space-between;
    gap: var(--uiSpace16);
    box-sizing: border-box;
    width: min(100%, calc(880px + var(--uiSpace24)));
    max-width: calc(880px + var(--uiSpace24));
    min-height: 0;
    padding: var(--uiSpace12) var(--uiSpace12) var(--uiSpace16);
    pointer-events: none;

    .previewTimelineRail {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace8);
      padding-left: var(--uiSpace16);
      border-left: 1.5px solid var(--uiBorderDefault);

      .previewStep {
        display: flex;
        align-items: center;
        gap: var(--uiSpace8);
        color: var(--uiTextSecondary);
        font-size: var(--uiFontLabel);

        .stepDot {
          width: 6px;
          height: 6px;
          margin-left: -20px;
          border-radius: var(--uiRadiusFull);
          background: var(--uiBorderControl);

          &.okDot { background: var(--uiSuccessIcon); }
        }

        code { color: var(--uiTextPrimary); font-family: var(--uiFontMono); }
        em {
          margin-left: auto;
          color: var(--uiTextTertiary);
          font-family: var(--uiFontMono);
          font-style: normal;
          font-variant-numeric: tabular-nums;
        }
      }
    }

    .previewDiffCard {
      overflow: hidden;
      border-radius: var(--uiRadiusMd);
      background: var(--uiFillSubtle);
      box-shadow: none;

      .previewDiffHead {
        display: flex;
        align-items: center;
        justify-content: space-between;
        padding: var(--uiSpace8) var(--uiSpace12);
        background: var(--uiFillSubtle);
        color: var(--uiTextSecondary);
        font-family: var(--uiFontMono);
        font-size: var(--uiFontCaption);

        .diffStat {
          display: flex;
          gap: var(--uiSpace8);
          font-variant-numeric: tabular-nums;

          em { font-style: normal; font-weight: 600; }
          .addCount { color: var(--uiDiffAddText); }
          .delCount { color: var(--uiDiffDelText); }
        }
      }

      .previewDiffBody {
        display: flex;
        flex-direction: column;
        padding: var(--uiSpace8) 0;
        font-family: var(--uiFontMono);
        font-size: var(--uiFontMonoSize);
        line-height: var(--uiLineMono);

        .diffLine {
          display: flex;
          gap: var(--uiSpace12);
          padding: 0 var(--uiSpace12);
          color: var(--uiTextSecondary);
          white-space: pre;

          span {
            width: 24px;
            color: var(--uiTextTertiary);
            text-align: right;
            font-variant-numeric: tabular-nums;
          }

          &.addLine { background: var(--uiDiffAddTint); color: var(--uiDiffAddText); }
          &.delLine { background: var(--uiDiffDelTint); color: var(--uiDiffDelText); }
        }
      }
    }

    .previewTerminal {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace4);
      padding: var(--uiSpace12);
      border-radius: var(--uiRadiusMd);
      background: var(--uiTerminalBg);
      font-family: var(--uiFontMono);
      font-size: var(--uiFontMonoSize);
      line-height: var(--uiLineMono);

      .termCmd { color: var(--uiTextPrimary); }
      .termPass { color: var(--uiSuccessText); }
    }
  }

  // 空态与三栏工作区同一套外边距：左侧顶栏 44 + 居中引导，右侧远程侧边栏卡片，两者间隔 12。
  .piEmptyShell {
    display: flex;
    gap: var(--uiSpace12);
    box-sizing: border-box;
    width: 100%;
    height: 100%;
    padding:
      var(--harnessTopGutter)
      var(--uiSpace12)
      max(var(--uiSpace12), env(safe-area-inset-bottom))
      max(var(--uiSpace12), var(--modeSwitchRailOffset, 0px));

    .emptyMain {
      display: flex;
      flex: 1;
      flex-direction: column;
      min-width: 0;
      min-height: 0;
    }

    .emptyHeader {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: var(--uiSpace12);
      flex-shrink: 0;
      height: 44px;
      padding: 0 var(--uiSpace8);

      .emptyHeaderLeft,
      .emptyHeaderRight {
        display: flex;
        align-items: center;
        gap: var(--uiSpace8);
      }

      .standaloneBrand {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace8);
        height: 28px;

        .standaloneTitle {
          color: var(--uiTextPrimary);
          font-size: var(--uiFontBodySm);
          font-weight: 600;
        }
      }

      .exitHomeButton {
        display: inline-flex;
        align-items: center;
        gap: var(--uiSpace6);
        height: 28px;
        padding: 0 var(--uiSpace12);
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: var(--uiFillDefault);
        color: var(--uiTextPrimary);
        font-size: var(--uiFontLabel);
        font-weight: 500;
        cursor: pointer;

        &:hover { background: var(--uiFillStrong); }
        &:focus-visible { outline: none; background: var(--uiFocusPlate); }
      }

      .iconActionButton {
        display: inline-flex;
        align-items: center;
        justify-content: center;
        width: 28px;
        height: 28px;
        padding: 0;
        border: 0;
        border-radius: var(--uiRadiusFull);
        background: transparent;
        color: var(--uiTextSecondary);
        cursor: pointer;

        &:hover:not(:disabled) { background: var(--uiFillSubtle); color: var(--uiTextPrimary); }
        &:focus-visible { outline: none; background: var(--uiFocusPlate); color: var(--uiTextPrimary); }
        &:disabled { opacity: 0.4; cursor: not-allowed; }
        &.active { background: var(--uiFillStrong); color: var(--uiTextPrimary); }
      }
    }

    // 引导内容在剩余区域里垂直居中、略偏上（底部留白比顶部多 44，抵掉顶栏的高度）。
    .piEmpty {
      display: flex;
      flex: 1;
      align-items: center;
      justify-content: center;
      min-height: 0;
      padding: var(--uiSpace24) var(--uiSpace16) calc(var(--uiSpace24) + 44px);
      overflow-y: auto;

      .emptyColumn {
        display: flex;
        flex-direction: column;
        align-items: center;
        gap: var(--uiSpace20);
        width: min(100%, 420px);

        .emptyIntro {
          display: flex;
          flex-direction: column;
          align-items: center;
          gap: var(--uiSpace8);
          text-align: center;

          .emptyTitle {
            margin: var(--uiSpace4) 0 0;
            color: var(--uiTextPrimary);
            font-family: var(--uiFontDisplayFamily);
            font-size: var(--uiFontHeading);
            font-weight: 600;
            line-height: var(--uiLineHeading);
            letter-spacing: -0.018em;
          }

          .emptySubtitle {
            margin: 0;
            color: var(--uiTextSecondary);
            font-size: var(--uiFontBodySm);
            line-height: var(--uiLineBodySm);
            text-wrap: pretty;
          }
        }

        .recentSection {
          display: flex;
          flex-direction: column;
          gap: var(--uiSpace8);
          width: 100%;
          margin-top: var(--uiSpace4);

          .recentLabel {
            padding: 0 var(--uiSpace8);
            color: var(--uiTextTertiary);
            font-size: var(--uiFontCaption);
            font-weight: 600;
          }

          .recentList {
            display: flex;
            flex-direction: column;
            gap: var(--uiSpace2);
            padding: var(--uiSpace6);
            border-radius: var(--uiRadiusMd);
            background: var(--uiBgNode);
            box-shadow: none;

            .recentItem {
              display: flex;
              align-items: center;
              justify-content: space-between;
              gap: var(--uiSpace12);
              width: 100%;
              height: 36px;
              padding: 0 var(--uiSpace10);
              border: 0;
              border-radius: var(--uiRadiusSm);
              background: transparent;
              color: var(--uiTextPrimary);
              font: inherit;
              text-align: left;
              cursor: pointer;
              transition: background-color var(--uiDurationFast) var(--uiEaseStandard);

              &.isActive { background: var(--uiFillDefault); }
              &:focus-visible { outline: none; background: var(--uiFocusPlate); }
              &:disabled { opacity: 0.4; cursor: not-allowed; }

              .recentName {
                overflow: hidden;
                font-size: var(--uiFontBodySm);
                font-weight: 500;
                text-overflow: ellipsis;
                white-space: nowrap;
              }

              .recentPath {
                flex-shrink: 0;
                max-width: 52%;
                overflow: hidden;
                color: var(--uiTextTertiary);
                font-family: var(--uiFontMono);
                font-size: var(--uiFontCaption);
                text-overflow: ellipsis;
                white-space: nowrap;
              }
            }
          }
        }
      }
    }
  }

  .tabularNums { font-variant-numeric: tabular-nums; }

  .remoteToggle {
    position: relative;

    .remoteCount {
      position: absolute;
      top: 1px;
      right: 1px;
      min-width: 12px;
      height: 12px;
      padding: 0 2px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiBrandFill);
      color: var(--uiTextOnBrand);
      font-size: 9px;
      line-height: 12px;
      text-align: center;
    }
  }

  .mirrorTag {
    display: inline-flex;
    flex-shrink: 1;
    align-items: center;
    min-width: 64px;
    max-width: 200px;
    gap: var(--uiSpace4);
    padding: 0 var(--uiSpace6);
    height: 22px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiFillSubtle);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
    white-space: nowrap;

    svg,
    .mirrorDot {
      flex-shrink: 0;
    }

    .mirrorHost {
      overflow: hidden;
      min-width: 0;
      text-overflow: ellipsis;
    }

    // 顶栏里的镜像标签：只有云图标与状态点
    &.compact {
      flex-shrink: 0;
      min-width: 0;
      max-width: none;
      padding: 0 var(--uiSpace6);
      cursor: default;
    }
  }

  :deep(.mirrorReviewTrigger) {
    flex-shrink: 0;
  }

  .mirrorReviewPill {
    display: inline-flex;
    flex-shrink: 0;
    align-items: center;
    gap: var(--uiSpace4);
    height: 22px;
    padding: 0 var(--uiSpace8);
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: var(--uiWarningTint);
    color: var(--uiWarningText);
    font: inherit;
    font-size: var(--uiFontCaption);
    font-weight: 500;
    white-space: nowrap;
    cursor: pointer;
    transition:
      background-color var(--uiDurationFast) var(--uiEaseStandard),
      color var(--uiDurationFast) var(--uiEaseStandard),
      transform var(--uiDurationInstant) var(--uiEaseStandard);

    svg {
      flex-shrink: 0;
      color: var(--uiWarningIcon);
    }

    &:hover {
      background: color-mix(in srgb, var(--uiWarningIcon) 22%, var(--uiWarningTint));
    }

    &:active {
      transform: scale(0.96);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
      color: var(--uiTextPrimary);
    }

    // 顶栏很窄时只留警示图标与个数
    @container (max-width: 480px) {
      .mirrorReviewLabel { display: none; }
    }
  }

  .mirrorDot {
    display: inline-block;
    flex-shrink: 0;
    width: 7px;
    height: 7px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiTextDisabled);

    &.overall {
      position: absolute;
      bottom: 2px;
      left: 2px;
    }

    &[data-tone="synced"] { background: var(--uiSuccessIcon); }
    &[data-tone="pending"],
    &[data-tone="transferring"] { background: var(--uiInfoIcon); }
    &[data-tone="attention"] { background: var(--uiWarningIcon); }
    &[data-tone="paused"] { background: var(--uiTextSecondary); }
    &[data-tone="error"] { background: var(--uiDangerIcon); }
  }

  .reconnectCapsule {
    display: inline-flex;
    flex-shrink: 0;
    align-items: center;
    gap: var(--uiSpace4);
    height: 24px;
    padding: 0 var(--uiSpace10);
    border: 0;
    border-radius: var(--uiRadiusFull);
    background: var(--uiWarningTint);
    color: var(--uiWarningText);
    font: inherit;
    font-size: var(--uiFontCaption);
    white-space: nowrap;
    cursor: pointer;

    &:hover { background: var(--uiFillDefault); }
    &:focus-visible { outline: none; background: var(--uiFocusPlate); }

    @container (max-width: 480px) {
      .reconnectLabel { display: none; }
    }
  }
}

// 宿主在页面之上另挂了一条全局拖动带（高 --windowInsetTop，macOS 40、Windows 36，z-index 1），它会压在顶边只留 12 的卡片顶栏上，
// 按下落在它身上就成了拖动窗口，顶栏按钮的上半截点不到。Harness 在前台时让它退场，只用页面自带、高度等于顶边外边距的那条；
// 切到其他一级入口后 Harness 留在后台（页面记忆），.harnessDragRegion 随 v-if 卸载，全局拖动带立即恢复，避免 Work / Science 无法拖动窗口。
:global(html:has(.harnessDragRegion) .windowDragRegion:not(.harnessDragRegion)) {
  display: none;
}

// Windows 保留顶部标题带拖动窗口，卡片顶栏不再兼作拖动区（拖动区里的文字收不到悬停，提示会失效）。
:global(html.winWindowInset .harnessPage .electrobun-webkit-app-region-drag:not(.windowDragRegion)) {
  -webkit-app-region: no-drag;
  app-region: no-drag;
}

.harnessRemoteDialogBody {
  max-height: min(68vh, 560px);
  overflow: hidden;
}

.mirrorReviewPopover {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);

  .mirrorReviewHead {
    display: flex;
    align-items: center;
    gap: var(--uiSpace6);
    color: var(--uiTextPrimary);
    font-size: var(--uiFontBodySm);
    font-weight: 600;

    .mirrorReviewIcon {
      flex-shrink: 0;
      color: var(--uiWarningIcon);
    }

    .mirrorReviewCount {
      margin-left: auto;
      padding: 0 var(--uiSpace6);
      height: 20px;
      display: inline-flex;
      align-items: center;
      border-radius: var(--uiRadiusFull);
      background: var(--uiWarningTint);
      color: var(--uiWarningText);
      font-size: var(--uiFontCaption);
      font-weight: 500;
    }
  }

  .mirrorReviewDesc {
    margin: 0;
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
    line-height: 1.6;
  }

  .mirrorReviewActions {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);
    padding-top: var(--uiSpace2);
  }
}

// 内核标志与角上的提示点：切换条、窄屏按钮与菜单共用；菜单挂在 body 下，所以写在页面样式外面。
.kernelMark {
  position: relative;
  display: inline-flex;
  flex-shrink: 0;

  .kernelLogo {
    width: 16px;
    height: 16px;
    object-fit: contain;

    &.monochrome {
      .dark & { filter: invert(1); }
    }
  }

  .kernelWarnDot {
    position: absolute;
    top: -1px;
    right: -4px;
    width: 6px;
    height: 6px;
    border-radius: var(--uiRadiusFull);
    background: var(--uiWarningIcon);

    &.kernelUpdateDot { background: var(--uiBrand); }
  }
}

.subAgentPopList {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace2);
  max-height: 360px;
  margin: 0;
  padding: 0;
  list-style: none;
  overflow-y: auto;

  .subAgentPopItem {
    display: grid;
    grid-template-columns: 24px minmax(0, 1fr) auto;
    align-items: center;
    column-gap: var(--uiSpace10);
    width: 100%;
    min-height: 44px;
    padding: var(--uiSpace6) var(--uiSpace10) var(--uiSpace6) var(--uiSpace8);
    border: 0;
    border-radius: var(--uiRadiusMd);
    background: transparent;
    color: var(--uiTextPrimary);
    text-align: left;
    cursor: pointer;

    &:hover, &:focus-visible { outline: none; background: var(--uiFillSubtle); }
    &.selected { background: var(--uiFillDefault); }

    .subPopMark {
      display: grid;
      grid-row: 1 / span 2;
      place-items: center;
      width: 24px;
      height: 24px;
      border-radius: var(--uiRadiusFull);
      background: var(--uiFillDefault);
      color: var(--uiTextSecondary);

      .subPopPulse {
        width: 7px;
        height: 7px;
        border-radius: var(--uiRadiusFull);
        background: var(--uiBrand);
        animation: subPopPulse var(--uiDurationPulse) var(--uiEaseInOut) infinite;
      }
    }

    &[data-status="running"] .subPopMark { background: var(--uiBrandContainer); }

    &[data-status="error"] .subPopMark {
      background: var(--uiDangerTint);
      color: var(--uiDangerIcon);
    }

    .subPopName {
      min-width: 0;
      overflow: hidden;
      font-size: var(--uiFontBodySm);
      font-weight: 500;
      line-height: var(--uiLineBodySm);
      text-overflow: ellipsis;
      white-space: nowrap;

      // 没有第二行时名称与图标居中对齐。
      &:nth-last-child(1), &:nth-last-child(2):has(+ .subPopFork) { grid-row: 1 / span 2; }
    }

    .subPopFork {
      color: var(--uiTextTertiary);

      &:last-child { grid-row: 1 / span 2; }
    }

    .subPopSummary {
      grid-row: 2;
      grid-column: 2 / -1;
      min-width: 0;
      overflow: hidden;
      color: var(--uiTextTertiary);
      font-size: var(--uiFontCaption);
      line-height: var(--uiLineCaption);
      text-overflow: ellipsis;
      white-space: nowrap;
    }
  }
}

@keyframes subPopPulse {
  0%, 100% { transform: scale(1); opacity: 0.92; }
  50% { transform: scale(1.16); opacity: 1; }
}

.harnessDrawerLeft-enter-active,
.harnessDrawerLeft-leave-active,
.harnessDrawerRight-enter-active,
.harnessDrawerRight-leave-active {
  transition: opacity var(--uiDurationBase) var(--uiEaseOutExpo);

  .drawerSheet {
    transition: transform var(--uiDurationSlow) var(--uiEaseOutExpo);
  }
}

.harnessDrawerLeft-enter-from,
.harnessDrawerLeft-leave-to {
  opacity: 0;

  .drawerSheet { transform: translateX(-24px); }
}

.harnessDrawerRight-enter-from,
.harnessDrawerRight-leave-to {
  opacity: 0;

  .drawerSheet { transform: translateX(24px); }
}

html.macLiveResizing .harnessPage .harnessWorkspace {
  .workspacePlate,
  .leftDockWrap,
  .rightDockWrap,
  .centerDockWrap,
  .columnResizer,
  .dockInner,
  .centerDockInner,
  .stageTopBar,
  :deep(.inspectorTabs),
  :deep(.panelHeader) {
    transition: none !important;
  }
}

@media (prefers-reduced-motion: reduce) {
  .harnessPage .harnessWorkspace {
    .workspacePlate,
    .leftDockWrap,
    .rightDockWrap,
    .centerDockWrap,
    .columnResizer,
    .dockInner,
    .centerDockInner,
    .drawerBackdrop:not([class*="-active"]) .drawerSheet.right,
    .stageTopBar,
    .columnResizer::after,
    .stageTopBar .kernelSwitcher .kernelSwitchThumb {
      transition: none;
    }

    .leftDockWrap.isCollapsed > .dockInner,
    .rightDockWrap.isCollapsed > .dockInner,
    &.swapped:not(.narrow) .workspacePlate .rightDockWrap.isCollapsed > .dockInner,
    &.maximized:not(.narrow) .workspacePlate .centerDockWrap > .centerDockInner {
      transform: none;
    }
  }

  .subAgentPopList .subPopPulse { animation: none; }
}
</style>
