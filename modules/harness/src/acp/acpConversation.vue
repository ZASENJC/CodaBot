<template>
  <div ref="rootRef" class="acpConversation">
    <!-- 主内容区域：引导卡 / 消息流 -->
    <div ref="scrollRef" class="acpScroll" @scroll.passive="onScroll">
      <sessionStart
        v-if="!session || (!session.messages.length && !turnActive) || needsSetup"
        :kernel="store.vendor"
        :name="isClaude ? 'Claude Code' : vendorLabel"
        :switchable="switchable"
        :directory="needsSetup ? undefined : directory"
        :version="status?.binaryVersion || status?.agyVersion"
        :tier="needsSetup ? undefined : activeTierName"
        @switchLocation="emit('switchLocation')">
        <div v-if="store.loadingStatus.value && (!status || awaitingClaudeAuth)" class="acpProgress" role="status">
          <component :is="spinnerIcon" :size="16" />
          正在检测…
        </div>
        <dshGuide
          v-else-if="isDsh && status && (!status.available || store.versionBlocked.value)"
          :store="store"
          @openSettings="onOpenSettings"
          @chooseKernel="emit('chooseKernel')" />
        <!-- 没装 / 路径不可用，或装了但启动、握手、状态检测失败 -->
        <div v-else-if="(status && !status.available) || store.startError.value" class="acpSetup" role="region" :aria-label="setupTitle">
          <strong>{{ setupTitle }}</strong>
          <p v-if="setupReason" class="acpCardDesc acpSetupReason">{{ setupReason }}</p>
          <div v-if="!isGeneric && status && (!status.available || status.configuredPath)" class="acpPathRow">
            <textInput
              v-model="pathDraft"
              size="small"
              :placeholder="`${binaryName} 可执行文件的绝对路径`"
              :aria-label="`${binaryName} 可执行文件绝对路径`"
              @keydown.enter.prevent="applyPathSettings" />
            <actionButton variant="ink" size="small" :disabled="store.loadingStatus.value" @click="applyPathSettings">
              保存并检测
            </actionButton>
          </div>
          <div class="acpCardActions">
            <actionButton size="small" :disabled="store.loadingStatus.value" @click="retryStart">
              {{ store.loadingStatus.value ? "正在检测…" : "重新检测" }}
            </actionButton>
            <actionButton v-if="store.reportIssue" size="small" @click="store.reportIssue('connect')">反馈兼容问题</actionButton>
            <actionButton size="small" @click="emit('chooseKernel')">换个内核</actionButton>
          </div>
        </div>
        <div v-else-if="needsLogin" class="acpAuthCard" role="region" :aria-label="`登录 ${vendorLabel}`">
          <div v-if="isCodex && store.authChallenge.value" class="acpAuthChallengeBox">
            <template v-if="store.authChallenge.value.userCode">
              <span class="acpAuthChallengeLabel">一次性设备码</span>
              <code class="acpAuthChallengeCode">{{ store.authChallenge.value.userCode }}</code>
            </template>
            <button
              v-if="store.authChallenge.value.authUrl || store.authChallenge.value.verificationUrl"
              type="button"
              class="acpAuthTextLink"
              @click="openAuthChallengeUrl">
              打开登录页
            </button>
          </div>

          <p v-if="isGrok" class="acpCardDesc">也可以在终端运行 <code>grok login</code>，完成后刷新状态。</p>
          <p v-else-if="isClaude" class="acpCardDesc">请在终端运行 <code>claude auth login</code>，完成后刷新状态。</p>
          <p v-else-if="isGeneric && !primaryOauthMethod" class="acpCardDesc">请在终端完成 {{ vendorLabel }} 登录，再刷新状态。</p>
          <div class="acpAuthPrimaryList">
            <actionButton
              v-if="canCreateBridgeSession"
              class="acpAuthMethodBtn"
              variant="secondary"
              size="medium"
              :disabled="store.loadingSession.value || store.authenticating.value"
              @click="newSourceSession(true)">
              使用 Coda 模型
            </actionButton>
            <actionButton
              v-if="primaryOauthMethod"
              class="acpAuthMethodBtn"
              variant="ink"
              size="medium"
              :disabled="store.authenticating.value"
              @click="onAuthenticate(primaryOauthMethod.id)">
              <component :is="spinnerIcon" v-if="store.authenticating.value && activeAuthMethod === primaryOauthMethod.id" class="acpSpin" :size="15" />
              <span>{{ authMethodLabel(primaryOauthMethod.id, primaryOauthMethod.name) }}</span>
            </actionButton>
            <div v-if="secondaryAuthMethods.length || isCodex" class="acpAuthSecondaryRow">
              <actionButton
                v-for="method in secondaryAuthMethods"
                :key="method.id"
                class="acpAuthSecondaryBtn"
                variant="secondary"
                size="small"
                :disabled="store.authenticating.value"
                @click="onAuthenticate(method.id)">
                <component :is="spinnerIcon" v-if="store.authenticating.value && activeAuthMethod === method.id" class="acpSpin" :size="14" />
                <span>{{ authMethodShortLabel(method.id, method.name) }}</span>
              </actionButton>
              <actionButton
                v-if="isCodex"
                class="acpAuthSecondaryBtn"
                variant="secondary"
                size="small"
                @click="onOpenSettings('account')">
                登录 Coda 账号
              </actionButton>
              <actionButton
                v-if="isCodex"
                class="acpAuthSecondaryBtn"
                variant="secondary"
                size="small"
                @click="onOpenSettings('providers')">
                添加供应商
              </actionButton>
            </div>
          </div>

          <div class="acpAuthFooter">
            <button type="button" class="acpAuthTextLink" :disabled="store.loadingStatus.value" @click="isGeneric ? retryLogin() : store.refreshStatus(true)">
              {{ store.loadingStatus.value ? "正在检查…" : "已在终端登录？刷新状态" }}
            </button>
            <button type="button" class="acpAuthTextLink" @click="emit('chooseKernel')">换个内核</button>
          </div>
        </div>
        <div v-else-if="store.loadingSession.value" class="acpProgress" role="status">
          <component :is="spinnerIcon" :size="16" />
          正在载入会话…
        </div>
        <dshNoModels v-else-if="isDsh && noUsableModels" :router="session?.router" @openSettings="onOpenSettings" @recheck="recheckModels" />
        <codexModelSetup
          v-else-if="isCodex && noUsableModels && !busy && session?.router?.state !== 'pending'"
          :loading="activeAuthMethod === 'chatgpt'"
          @login="onAuthenticate('chatgpt')"
          @openSettings="onOpenSettings"
          @recheck="recheckModels" />
        <div v-else-if="session && isReady && !noUsableModels && !permissionLocked && !isGrok && !isClaude" class="acpPermissions">
          <actionButton
            variant="ghost"
            size="small"
            :disabled="store.loadingStatus.value"
            :title="`本机文件与命令权限：${permissionSummary}`"
            @click="modePopOpen = true">
            <component :is="fullAccess ? IconShieldOff : modeIcon(modeOption?.currentValue ?? '')" :size="15" aria-hidden="true" />
            <span class="permissionLabel" :class="{ warn: permissionWarn }">权限 · {{ permissionSummary }}</span>
            <icon-chevron-down :size="13" aria-hidden="true" />
          </actionButton>
        </div>
      </sessionStart>

      <!-- 消息流 -->
      <div v-else ref="messageListRef" class="acpMessageList" data-harness-quote-root="1">
        <messageRows
          :messages="session.messages"
          :busy="busy"
          :turnMarks="store.turnMarks"
          :directory="session.directory || directory"
          showBrowserPreview
          :activeBrowserSessionId="session.browserSessionId"
          :capabilities="rowCapabilities"
          :actionsDisabled="busy || store.loadingSession.value || Boolean(forkingMessageId)"
          :forkingId="forkingMessageId"
          @fork="onForkMessage" />

        <!-- 非正常结束原因提示（max_tokens / max_turn_requests / refusal / cancelled） -->
        <div v-if="!busy && stopReasonNotice" class="acpStopNote" :class="stopReasonNotice.tone" role="status" data-quote-skip="1">
          {{ stopReasonNotice.text }}
        </div>

        <!-- 待审批权限卡（C-6） -->
        <acpPermissionCard
          v-for="perm in session.pendingPermissions"
          :key="perm.requestId"
          :perm="perm"
          :vendor="store.vendor"
          :vendorLabel="store.label"
          :directory="directory"
          :sessionDirectory="session.directory"
          @answer="answerPermission(store, session!.sessionId, perm, $event)" />

        <!-- 待答复提问卡；供应商没有提问表单时不显示，等主人决定的计划在计划卡上答 -->
        <template v-if="features.elicit">
          <acpQuestionCard
            v-for="elicit in openQuestions"
            :key="elicit.requestId"
            data-quote-skip="1"
            :elicit="elicit"
            :vendorLabel="vendorLabel"
            :reply="(action, content) => answerQuestion(store, session!.sessionId, elicit.requestId, action, content)" />
        </template>

        <!-- 主持的工作流里，各步等主人处理的授权与提问 -->
        <flowAsks :asks="stepAsks" :answer="answerPermission" :reply="answerQuestion" />

        <!-- 会话里没有能选的模型：dsh 展示专用引导卡；codex 给出登录 ChatGPT / Coda / 自定义供应商入口 -->
        <dshNoModels v-if="isDsh && noUsableModels && !busy" inline :router="session.router" @openSettings="emit('openSettings', $event)" @recheck="recheckModels" />
        <codexModelSetup v-else-if="isCodex && noUsableModels && !busy" :loading="activeAuthMethod === 'chatgpt'" @login="onAuthenticate('chatgpt')" @openSettings="onOpenSettings" @recheck="recheckModels" />
      </div>
    </div>
    <backToLatest
      :visible="Boolean(session?.messages.length) && !needsSetup && !following"
      :pending="session?.pendingPermissions.length ? 'permission' : session?.pendingElicitations.length ? 'question' : stepAsks.length ? 'step' : undefined"
      @go="pinToBottom" />

    <!-- 内核自己的功能：审查、目标、回合、历史、插件等，由斜线命令与加号菜单打开 -->
    <kernelPanel
      v-if="openPage && session?.sessionId === openPage.sessionId"
      :key="openPage.serial"
      :store="store"
      :sessionId="openPage.sessionId"
      :page="openPage.page"
      :seed="openPage.seed"
      @useSkill="onUseSkill"
      @close="openPage = undefined" />
    <div v-if="session && turnActive && !isReady" class="acpBar" :class="{ isWide: composerExpanded }" role="status">
      <span class="barText">{{ setupReason || setupTitle }}</span>
      <actionButton @click="store.cancelTurn(session!.sessionId)">{{ stopLabel }}</actionButton>
    </div>
    <div v-else-if="store.startError.value && !needsSetup" class="acpBar" :class="{ isWide: composerExpanded }" role="status">
      <span class="barText" :title="store.startError.value">无法连接 {{ vendorLabel }}：{{ store.startError.value }}</span>
      <actionButton :loading="store.loadingStatus.value" @click="retryStart">重新检测</actionButton>
      <actionButton v-if="store.reportIssue" @click="store.reportIssue('connect')">反馈兼容问题</actionButton>
    </div>
    <div v-else-if="store.reportIssue && session && !busy && !openPage && store.failedTurn.value"
      class="acpBar" :class="{ isWide: composerExpanded }" role="status">
      <span class="barText">{{ store.failedTurn.value.operation ? "内核操作未完成" : "本轮未完成" }}</span>
      <actionButton @click="reportFailure">反馈兼容问题</actionButton>
      <actionButton @click="store.dismissFailure()">关闭</actionButton>
    </div>
    <div v-else-if="store.reportIssue && session?.compatibility?.protocolIssue && !issueDismissed && !openPage"
      class="acpBar" :class="{ isWide: composerExpanded }" role="status">
      <span class="barText">已拒绝当前版本尚不支持的内核请求</span>
      <actionButton @click="store.reportIssue('protocol', 'clientRequest')">反馈兼容问题</actionButton>
      <actionButton @click="issueDismissed = true">关闭</actionButton>
    </div>
    <div v-else-if="session?.codexWriterBusy" class="acpBar" :class="{ isWide: composerExpanded }" role="status">
      <span class="barText">其他 Codex 进程正在使用这个会话，现在只能看历史</span>
      <actionButton :disabled="store.loadingSession.value" @click="store.openSession(session.directory, session.sessionId)">重新连接</actionButton>
    </div>
    <div v-else-if="goal && goalStep && openPage?.page !== 'goal'" class="acpBar" :class="{ isWide: composerExpanded }" :data-status="goal.status">
      <button type="button" class="barOpen" :title="[goal.objective, goal.reason, goalProgress(goal)].filter(Boolean).join('\n')" @click="openKernelPage('goal')">
        <icon-target class="barIcon" :size="15" aria-hidden="true" />
        <strong>{{ goalLabels[goal.status] }}</strong>
        <span class="barText">{{ goal.reason || goal.objective }}</span>
        <span class="barMeta">{{ goalBrief(goal) }}</span>
      </button>
      <actionButton iconOnly :aria-label="goalStep.label" :title="goalStep.label" :loading="steppingGoal" @click="stepGoal">
        <component :is="goalStep.icon" :size="16" aria-hidden="true" />
      </actionButton>
    </div>

    <!-- 输入框上方一行：任务清单（update_steps / ACP plan）、子代理与后台任务 -->
    <acpPlanDock
      v-if="isReady && session && features.plan"
      :store="store"
      :sessionId="session.sessionId"
      :plan="session.plan ?? []"
      :messages="session.messages"
      :turnMarks="store.turnMarks"
      :running="Boolean(session.running)"
      :busy="busy"
      :expanded="composerExpanded"
      :directory="directory"
      :modelName="modelName" />

    <!-- 排队中的消息（不支持回合内追加输入的供应商）：回合结束后按顺序自动发出，可撤回或删除 -->
    <acpQueueDock
      v-if="isReady && session"
      :items="queuedItems"
      :running="Boolean(session.running)"
      :paused="queuePause"
      :expanded="composerExpanded"
      @withdraw="onWithdrawQueued"
      @remove="onRemoveQueued"
      @resume="onResumeQueue" />

    <!-- 对话框上方像素风格状态进度行（自适应跟随输入浮岛宽度与高度） -->
    <harnessProgress
      v-if="isReady"
      :status="progressStatus"
      :timing="busy"
      :sessionKey="session?.sessionId ?? ''"
      :toolCount="turnProgress.toolCount"
      :turnStartedAt="turnProgress.turnStartedAt"
      :tps="liveTps"
      :expanded="composerExpanded" />

    <!-- 底部输入浮岛 -->
    <div
      v-if="isReady"
      ref="composerRef"
      class="acpComposer harnessSurface"
      :class="{
        harnessExpanded: composerExpanded,
        harnessCollapsed: !composerExpanded,
        harnessOverflowVisible: composerOverflowVisible,
        draggingAttachments,
      }"
      @pointerdown="onComposerPointerDown"
      @focusin="onComposerFocusIn"
      @focusout="onComposerFocusOut"
      @dragenter.capture="onDragEnter"
      @dragover.capture="onDragOver"
      @dragleave.capture="onDragLeave"
      @drop.capture="onDropFiles">
      <div v-if="matchingCommands.length" :id="slashListId" class="acpFloatingPopup acpSlashPopup" role="listbox" aria-label="会话指令与桌面操作">
        <button
          v-for="(cmd, index) in matchingCommands"
          :id="`${slashListId}-${index}`"
          :key="cmd.key"
          type="button"
          role="option"
          tabindex="-1"
          class="acpSlashItem"
          :class="{ active: index === activeSlashIndex }"
          :aria-selected="index === activeSlashIndex"
          @mouseenter="activeSlashKey = cmd.key"
          @mousedown.prevent
          @click="applySlashCommand(cmd)">
          <span class="acpSlashName">{{ commandPrefix(cmd) }}{{ cmd.name }}<template v-if="cmd.hint"> {{ cmd.hint }}</template></span>
          <span class="acpSlashDesc">{{ cmd.description }}</span>
          <span class="acpSlashSource">{{ cmd.desktop ? "桌面面板" : vendorLabel }}</span>
        </button>
      </div>

      <!-- 工程文件引用浮层（输入 @ 或 + 菜单触发） -->
      <fileMentionMenu
        ref="fileMentionRef"
        :directory="session?.directory || directory"
        :query="fileMention.query.value"
        :editor="textareaRef"
        @select="onSelectFileMention"
        @dismiss="fileMention.dismiss" />

      <div class="harnessCardShell">
        <component :is="glowField" v-if="glowField" :on="true" :live="busy" />
        <div v-if="draggingAttachments" class="attachmentDropHint" role="status">
          <icon-paperclip :size="20" aria-hidden="true" />
          <span>松开添加图片</span>
          <small>{{ isAgy ? "支持常见图片格式" : "PNG、JPEG、WebP、GIF" }}</small>
        </div>

        <!-- 划词引用托盘 -->
        <quoteTray
          v-if="draftQuotes.length"
          :quotes="draftQuotes"
          :disabled="store.loadingSession.value"
          @remove="removeDraftQuote"
          @clear="draftQuotes = []"
          @updateReply="updateDraftQuoteReply"
          @submit="onSubmit" />

        <!-- 附件预览行；接着旧 Coda 会话聊时先标出接的是哪段 -->
        <div v-if="draftAttachments.length || continueFrom" class="acpDraftAttachments">
          <span v-if="continueFrom" class="acpDraftChip" :title="`第一条消息会附上「${continueFrom.title}」的对话记录`">
            <icon-history :size="12" aria-hidden="true" />
            <span>接续：{{ continueFrom.title }}</span>
            <button type="button" class="acpChipRemove" aria-label="不带上旧对话" @click="continueFrom = undefined">×</button>
          </span>
          <span v-for="(item, idx) in draftAttachments" :key="idx" class="acpDraftChip">
            <button
              v-if="imageEditor && item.payload.type === 'image'"
              type="button"
              class="acpChipOpenBtn"
              title="点击编辑图片附件"
              @click="openDraftImageEditor(idx)">
              <icon-photo :size="12" aria-hidden="true" />
              <span>{{ item.label }}</span>
            </button>
            <template v-else>
              <icon-paperclip :size="12" aria-hidden="true" />
              <span>{{ item.label }}</span>
            </template>
            <button type="button" class="acpChipRemove" aria-label="移除附件" @click="draftAttachments.splice(idx, 1)">×</button>
          </span>
        </div>

        <div class="senderBody">
          <div class="senderInput">
            <textarea
              ref="textareaRef"
              v-model="inputText"
              class="acpTextarea"
              :aria-controls="matchingCommands.length ? slashListId : undefined"
              :aria-activedescendant="matchingCommands.length ? `${slashListId}-${activeSlashIndex}` : undefined"
              aria-autocomplete="list"
              rows="1"
              :disabled="store.loadingSession.value"
              :placeholder="sendBlock ? sendBlock : draftQuotes.length ? (hasQuoteReply ? '可选：补充整体说明…' : '针对引用内容输入回复，或在上方逐条填写…') : session?.running ? (steeringQueued ? '回合结束后自动发送，Enter 加入排队…' : '输入消息以引导当前执行，Enter 发送…') : `向 ${vendorLabel} 发送指令…`"
              @input="adjustTextareaHeight"
              @click="fileMention.update()"
              @keyup="fileMention.update"
              @blur="fileMention.close"
              @keydown="onKeydown"
              @paste="onPaste" />
          </div>

          <div
            class="senderActionsShell harnessActionsDrawer"
            :inert="!composerExpanded ? true : undefined"
            :aria-hidden="!composerExpanded ? 'true' : undefined">
            <div class="senderActionsInner">
              <div class="senderActions">
                <!-- 左侧：+ 功能菜单 + 模型选择 -->
                <div class="harnessLeadingControls">
                  <dropdownMenu
                    trigger="click"
                    placement="top-start"
                    :offset="8"
                    :disabled="store.loadingSession.value"
                    menuClass="harnessPlusMenu"
                    menuLabel="添加附件与功能"
                    @command="onPlusCommand">
                    <actionButton
                      class="harnessPlusButton"
                      iconOnly
                      compactTouch
                      :disabled="store.loadingSession.value"
                      aria-label="更多功能"
                      title="添加图片、引用文件或调用命令">
                      <icon-plus :size="16" aria-hidden="true" />
                    </actionButton>
                    <template #dropdown>
                      <dropdownItem v-if="status?.promptCapabilities?.image" command="image" :icon="IconPhoto">
                        <span class="harnessPlusItemLabel">添加图片</span>
                      </dropdownItem>
                      <dropdownItem v-if="canAttachAudio" command="audio" :icon="IconMusic">
                        <span class="harnessPlusItemLabel">添加音频</span>
                      </dropdownItem>
                      <dropdownItem command="file" :icon="IconAt">
                        <span class="harnessPlusItemLabel">引用工程文件</span>
                        <kbd class="harnessPlusShortcut" aria-hidden="true">@</kbd>
                      </dropdownItem>
                      <dropdownItem v-for="item in plusCommands" :key="item.name" :command="item.name" :icon="item.icon">
                        <span class="harnessPlusItemLabel">{{ item.title }}</span>
                        <kbd class="harnessPlusShortcut" aria-hidden="true">/{{ item.name }}</kbd>
                      </dropdownItem>
                      <dropdownItem command="slash" :icon="IconBook">
                        <span class="harnessPlusItemLabel">调用斜线命令</span>
                        <kbd class="harnessPlusShortcut" aria-hidden="true">/</kbd>
                      </dropdownItem>
                      <dropdownItem
                        v-if="features.fork && status?.capabilities?.fork && session?.messages.length && !busy"
                        command="fork"
                        :icon="IconGitFork">
                        <span class="harnessPlusItemLabel">分叉当前会话</span>
                      </dropdownItem>
                      <dropdownItem v-if="!isGeneric" command="binaryPath" :icon="IconTerminal2">
                        <span class="harnessPlusItemLabel">设置 {{ binaryName }} 路径</span>
                      </dropdownItem>
                      <dropdownItem v-if="!isGeneric" command="remoteToolkit" :icon="IconServer">
                        <span class="harnessPlusItemLabel">远程 VPS 工具包</span>
                        <span class="harnessPlusShortcut acpToolkitState">{{ status?.remoteToolkit ? "开" : "关" }}</span>
                      </dropdownItem>
                      <dropdownItem v-if="!isGeneric" command="workspaceToolkit" :icon="IconUsersGroup">
                        <span class="harnessPlusItemLabel">协作空间工具包</span>
                        <span class="harnessPlusShortcut acpToolkitState">{{ status?.workspaceToolkit ? "开" : "关" }}</span>
                      </dropdownItem>
                      <dropdownItem v-if="!isGeneric" command="browserToolkit" :icon="IconBrowser">
                        <span class="harnessPlusItemLabel">Coda 浏览器工具包</span>
                        <span class="harnessPlusShortcut acpToolkitState">{{ browserToolkitEnabled ? "自动" : "关" }}</span>
                      </dropdownItem>
                      <dropdownItem v-if="!isGeneric" command="memoryToolkit" :icon="IconBrain">
                        <span class="harnessPlusItemLabel">工程记忆</span>
                        <span class="harnessPlusShortcut acpToolkitState">{{ (status?.memoryToolkit ?? true) ? "开" : "关" }}</span>
                      </dropdownItem>
                      <dropdownItem v-if="!isGeneric && !isGrok" command="sessionToolkit" :icon="IconMessages">
                        <span class="harnessPlusItemLabel">会话互通</span>
                        <span class="harnessPlusShortcut acpToolkitState">{{ (status?.sessionToolkit ?? true) ? "开" : "关" }}</span>
                      </dropdownItem>
                      <dropdownItem
                        v-if="isCodex && features.auth && !status?.capabilities?.logout"
                        command="loginCodex"
                        :icon="IconLogin">
                        <span class="harnessPlusItemLabel">登录 Codex / ChatGPT 账号</span>
                      </dropdownItem>
                      <dropdownItem
                        v-if="!isGeneric && features.auth && status?.capabilities?.logout && status?.authState === 'authenticated'"
                        command="logout"
                        :icon="IconLogout">
                        <span class="harnessPlusItemLabel">退出 {{ vendorLabel }} 账号</span>
                      </dropdownItem>
                    </template>
                  </dropdownMenu>

                  <!-- 模型选择：列表由宿主提供，与 Science 单聊同一份 -->
                  <div v-if="modelOption" class="acpModelSlot">
                    <popoverPanel
                      v-model:visible="modelPopOpen"
                      trigger="click"
                      placement="top-start"
                      :offset="10"
                      :width="296"
                      :popperStyle="{ padding: 'var(--uiSpace8)' }"
                      :panelLabel="`选择 ${vendorLabel} 模型`">
                      <template #reference>
                        <button
                          type="button"
                          class="acpModelTrigger"
                          :class="{ isOpen: modelPopOpen, isStale: currentModelIssue }"
                          :disabled="store.loadingSession.value"
                          :title="[modelNamer?.(modelOption.currentValue).text, currentModelIssue?.reason].filter(Boolean).join(' · ')"
                          :aria-label="`当前模型：${currentModelText}`">
                          <modelIcon v-if="modelIcon" :model="modelIconName(modelOption.currentValue)" :size="15" class="acpModelIcon" />
                          <icon-sparkles v-else :size="15" class="acpModelIcon" aria-hidden="true" />
                          <span class="acpModelName">{{ currentModelText }}</span>
                          <icon-chevron-down :size="13" class="acpModelChevron" aria-hidden="true" />
                        </button>
                      </template>
                      <kernelModelList
                        :key="session?.sessionId"
                        :showSource="canCreateBridgeSession"
                        :option="modelOption"
                        :router="session?.router"
                        :vendor="store.vendor"
                        :codexLoginNeeded="codexLoginNeeded"
                        :loading="store.refreshingCatalog.value"
                        :ariaLabel="`${vendorLabel} 模型列表`"
                        @pick="pickConfigOption(modelOption.id, $event, 'model')"
                        @openSettings="onOpenSettings"
                        @login="onCodexQuickLogin" />
                      <button
                        v-if="canCreateBridgeSession"
                        type="button"
                        class="grokModelSource"
                        :disabled="store.loadingSession.value"
                        @click="newSourceSession(!isBridgeSession)">
                        <span>{{ isBridgeSession ? (isClaude ? "用 Claude 原生模型新建对话" : "用 Grok 原生模型新建对话") : "用 Coda 账号或自定义模型新建对话" }}</span>
                        <icon-chevron-right :size="15" aria-hidden="true" />
                      </button>
                    </popoverPanel>
                  </div>
                </div>

                <!-- 右侧：思考强度（thinkingSlider 滑块）、额外配置、Token 用量、执行模式与透明设置 -->
                <thinkingSlider
                  v-if="thinkingSlider && thinkingSliderState"
                  :modelValue="thinkingSliderState.current"
                  :levels="thinkingSliderState.levels"
                  :allowDefault="thinkingSliderState.defaultRaw !== undefined"
                  :active="true"
                  :disabled="store.loadingSession.value"
                  @commit="onCommitThinkingLevel" />
                <popoverPanel
                  v-else-if="thinkingOption"
                  v-model:visible="thinkingPopOpen"
                  trigger="click"
                  placement="top-end"
                  :offset="10"
                  :width="220"
                  :popperStyle="{ padding: 'var(--uiSpace6)' }"
                  panelLabel="思考强度">
                  <template #reference>
                    <button
                      type="button"
                      class="acpThinkingTrigger"
                      :class="{ isOpen: thinkingPopOpen, isExplicit: thinkingOption.currentValue !== 'off' && thinkingOption.currentValue !== '' }"
                      :disabled="store.loadingSession.value"
                      :title="`思考强度：${currentThinkingLabel}`"
                      :aria-label="`思考强度：${currentThinkingLabel}`">
                      <span>思考 · {{ shortThinkingLabel(currentThinkingLabel) }}</span>
                    </button>
                  </template>
                  <div class="acpOptionMenu" role="radiogroup" aria-label="思考强度">
                    <button
                      v-for="choice in thinkingOption.options"
                      :key="choice.value"
                      type="button"
                      role="radio"
                      class="acpOptionRow"
                      :aria-checked="choice.value === thinkingOption.currentValue"
                      @click="pickConfigOption(thinkingOption.id, choice.value, 'thinking')">
                      <span class="acpOptionText">
                        <strong>{{ thinkingChoiceLabel(choice) }}</strong>
                        <span v-if="choice.description">{{ choice.description }}</span>
                      </span>
                      <icon-check v-if="choice.value === thinkingOption.currentValue" class="acpOptionCheck" :size="15" aria-hidden="true" />
                    </button>
                  </div>
                </popoverPanel>

                <!-- 计划模式：先商量计划、定下来再动手 -->
                <button
                  v-if="planOption"
                  type="button"
                  class="acpThinkingTrigger acpPlanToggle"
                  :class="{ isExplicit: planning }"
                  :aria-pressed="planning"
                  :disabled="store.loadingSession.value || session?.running || switchingPlan"
                  :title="planning ? '计划模式已开，点击关闭' : '计划模式：先商量计划，定下来再动手'"
                  @click="setPlanMode(!planning)">
                  <icon-list-check :size="14" aria-hidden="true" />
                  <span>计划</span>
                </button>

                <!-- 动态额外配置项兜底 -->
                <popoverPanel
                  v-for="extra in extraConfigOptions"
                  :key="extra.id"
                  v-model:visible="extraPopOpen[extra.id]"
                  trigger="click"
                  placement="top-end"
                  :offset="10"
                  :width="220"
                  :popperStyle="{ padding: 'var(--uiSpace6)' }"
                  :panelLabel="extra.name">
                  <template #reference>
                    <button
                      type="button"
                      class="acpThinkingTrigger"
                      :disabled="store.loadingSession.value"
                      :title="`${extra.name}：${currentOptionLabel(extra)}`">
                      <span>{{ currentOptionLabel(extra) }}</span>
                    </button>
                  </template>
                  <div class="acpOptionMenu" role="radiogroup" :aria-label="extra.name">
                    <button
                      v-for="choice in extra.options"
                      :key="choice.value"
                      type="button"
                      role="radio"
                      class="acpOptionRow"
                      :aria-checked="choice.value === extra.currentValue"
                      @click="pickConfigOption(extra.id, choice.value, extra.id)">
                      <span class="acpOptionText">
                        <strong>{{ choice.name }}</strong>
                        <span v-if="choice.description">{{ choice.description }}</span>
                      </span>
                      <icon-check v-if="choice.value === extra.currentValue" class="acpOptionCheck" :size="15" aria-hidden="true" />
                    </button>
                  </div>
                </popoverPanel>

                <!-- 上下文窗口实时占用环 + 回合 Token 明细弹层（来自 ACP usage_update） -->
                <popoverPanel
                  v-if="hasUsageInfo"
                  v-model:visible="usagePopOpen"
                  trigger="hover"
                  placement="top-end"
                  :offset="10"
                  :width="276"
                  panelLabel="上下文与 Token 用量">
                  <template #reference>
                    <actionButton
                      class="acpActionIconBtn acpContextBtn"
                      iconOnly
                      compactTouch
                      :aria-label="contextUsageAriaLabel"
                      :title="contextUsageAriaLabel"
                      @click="usagePopOpen = !usagePopOpen">
                      <svg class="acpContextRing" viewBox="0 0 18 18" width="16" height="16" aria-hidden="true">
                        <circle class="ringTrack" cx="9" cy="9" r="7" fill="none" stroke-width="1.8" />
                        <circle
                          class="ringFill"
                          cx="9"
                          cy="9"
                          r="7"
                          fill="none"
                          stroke-width="1.8"
                          stroke-linecap="round"
                          :stroke="contextRingColor"
                          :stroke-dasharray="ringCircumference"
                          :stroke-dashoffset="contextRingOffset" />
                      </svg>
                    </actionButton>
                  </template>
                  <div class="acpUsagePopover">
                    <template v-if="session?.contextUsage && session.contextUsage.size > 0">
                      <div class="acpUsageHead">
                        <span>上下文窗口</span>
                        <span class="acpUsagePct tabularNums">{{ contextPercent.toFixed(1) }}%</span>
                      </div>
                      <div class="acpUsageRow tabularNums">
                        <span>{{ session.contextUsage.used.toLocaleString() }} / {{ session.contextUsage.size.toLocaleString() }} tok</span>
                      </div>
                      <div class="acpUsageTrack">
                        <div class="acpUsageBar" :style="{ width: `${Math.min(100, contextPercent)}%`, background: contextRingColor }" />
                      </div>
                    </template>
                    <template v-if="session?.usage?.totalTokens">
                      <div class="acpUsageHead">
                        <span>最近回合用量</span>
                        <span class="tabularNums">{{ formatTokens(session.usage.totalTokens) }}</span>
                      </div>
                      <div class="acpUsageRow tabularNums">
                        <span>输入</span>
                        <span>{{ session.usage.inputTokens.toLocaleString() }} tok</span>
                      </div>
                      <div class="acpUsageRow tabularNums">
                        <span>输出</span>
                        <span>{{ session.usage.outputTokens.toLocaleString() }} tok</span>
                      </div>
                      <div v-if="session.usage.cachedReadTokens > 0" class="acpUsageRow tabularNums">
                        <span>缓存读取</span>
                        <span>{{ session.usage.cachedReadTokens.toLocaleString() }} tok{{ cacheHitSuffix }}</span>
                      </div>
                      <div v-if="session.usage.thoughtTokens > 0" class="acpUsageRow tabularNums">
                        <span>思考</span>
                        <span>{{ session.usage.thoughtTokens.toLocaleString() }} tok</span>
                      </div>
                    </template>
                    <div v-if="session?.contextUsage?.costAmount !== undefined" class="acpUsageRow tabularNums">
                      <span>预估费用</span>
                      <span>{{ session.contextUsage.costAmount.toFixed(4) }} {{ session.contextUsage.costCurrency || "USD" }}</span>
                    </div>
                  </div>
                </popoverPanel>

                <!-- 权限：agy 会话模式 + 进程级的终端沙盒与完全访问（A-D12）；工作流的只读子会话锁住 -->
                <span v-if="permissionLocked" class="acpActionIconBtn acpPermissionLock" role="img" aria-label="这个会话由工作流设为只读" title="这个会话由工作流设为只读">
                  <icon-shield-lock :size="18" aria-hidden="true" />
                </span>
                <popoverPanel
                  v-else-if="session?.codaToolsFull != null || (!isGrok && !isClaude)"
                  v-model:visible="modePopOpen"
                  trigger="click"
                  placement="top-end"
                  :offset="10"
                  :width="288"
                  :popperStyle="{ padding: 'var(--uiSpace6)' }"
                  :panelLabel="`${vendorLabel} 权限`">
                  <template #reference>
                    <actionButton
                      class="acpActionIconBtn"
                      :class="{ isWarn: permissionWarn }"
                      iconOnly
                      compactTouch
                      :disabled="store.loadingSession.value || store.loadingStatus.value"
                      :aria-busy="store.loadingStatus.value || undefined"
                      :title="`权限：${permissionSummary}`"
                      :aria-label="`权限：${permissionSummary}`">
                      <component :is="fullAccess ? IconShieldOff : modeIcon(modeOption?.currentValue ?? '')" :size="18" aria-hidden="true" />
                    </actionButton>
                  </template>
                  <div class="acpOptionMenu acpPermissionMenu">
                    <div v-if="session?.codaToolsFull != null" class="acpOptionGroup" role="radiogroup" aria-label="Coda 工具授权">
                      <div class="acpOptionTitle">Coda 工具授权</div>
                      <button v-for="item in toolModes" :key="item.value" type="button" role="radio"
                        class="acpOptionRow" :aria-checked="session.codaToolsFull === item.full"
                        :disabled="busy || changingTools" @click="pickToolAccess(item.full)">
                        <icon-shield-check class="acpOptionLeadIcon" :size="16" />
                        <span class="acpOptionText"><strong>{{ item.value }}</strong></span>
                        <icon-check v-if="session.codaToolsFull === item.full" class="acpOptionCheck" :size="15" />
                      </button>
                    </div>
                    <div v-if="modeOption" class="acpOptionTitle">{{ vendorLabel }} 权限</div>
                    <!-- DeepSeek Harness / Codex：会话级权限预设，完全访问单独放在下方、须确认 -->
                    <template v-if="isPresetPermissions">
                      <div v-if="modeOption && features.modes" class="acpOptionGroup" role="radiogroup" :aria-label="`${vendorLabel} 权限预设`">
                        <button
                          v-for="choice in dshPresetChoices"
                          :key="choice.value"
                          type="button"
                          role="radio"
                          class="acpOptionRow"
                          :aria-checked="choice.value === modeOption.currentValue"
                          @click="pickDshPreset(choice.value)">
                          <component :is="modeIcon(choice.value)" class="acpOptionLeadIcon" :size="16" aria-hidden="true" />
                          <span class="acpOptionText">
                            <strong>{{ modeCopy(choice).label }}</strong>
                            <span v-if="modeCopy(choice).description">{{ modeCopy(choice).description }}</span>
                          </span>
                          <icon-check v-if="choice.value === modeOption.currentValue" class="acpOptionCheck" :size="15" aria-hidden="true" />
                        </button>
                      </div>
                      <div v-if="modeOption && features.modes && dshFullAccessChoice" class="acpOptionGroup" role="group" aria-label="完全访问">
                        <button
                          type="button"
                          role="switch"
                          class="acpOptionRow acpOptionWarn"
                          :aria-checked="fullAccess"
                          @click="toggleDshFullAccess()">
                          <icon-shield-off class="acpOptionLeadIcon" :size="16" aria-hidden="true" />
                          <span class="acpOptionText">
                            <strong>完全访问</strong>
                            <span>不弹授权卡，越界写文件与命令直接执行</span>
                          </span>
                          <icon-check v-if="fullAccess" class="acpOptionCheck" :size="15" aria-hidden="true" />
                        </button>
                      </div>
                      <p v-if="!modeOption || !features.modes" class="acpOptionFoot acpOptionFootAlone">由 {{ vendorLabel }} 决定：没有可切换的权限预设，工具权限按它自己的规则与授权卡执行。</p>
                      <p v-else-if="isCodex && (busy || goal?.status === 'active')" class="acpOptionFoot">
                        {{ goal?.status === 'active' ? "切换会暂停目标并停止当前任务。" : fullAccess || modeOption?.currentValue === 'native' ? "切换权限会停止当前任务。" : "新权限从下一轮生效，当前任务沿用原权限。" }}
                      </p>
                    </template>
                    <template v-else>
                      <div v-if="modeOption" class="acpOptionGroup" role="radiogroup" :aria-label="`${vendorLabel} 会话模式`">
                        <button
                          v-for="choice in modeOption.options"
                          :key="choice.value"
                          type="button"
                          role="radio"
                          class="acpOptionRow"
                          :aria-checked="choice.value === modeOption.currentValue"
                          @click="pickConfigOption(modeOption.id, choice.value, 'mode')">
                          <component :is="modeIcon(choice.value)" class="acpOptionLeadIcon" :size="16" aria-hidden="true" />
                          <span class="acpOptionText">
                            <strong>{{ modeCopy(choice).label }}</strong>
                            <span v-if="modeCopy(choice).description">{{ modeCopy(choice).description }}</span>
                          </span>
                          <icon-check v-if="choice.value === modeOption.currentValue" class="acpOptionCheck" :size="15" aria-hidden="true" />
                        </button>
                      </div>
                      <p v-else class="acpOptionFoot">{{ binaryName }} 没有提供会话模式，权限按它本机的规则走。</p>
                      <div class="acpOptionGroup" aria-label="进程选项">
                        <span class="acpOptionCaption">进程选项 · 切换会重启 agy</span>
                        <button
                          type="button"
                          role="switch"
                          class="acpOptionRow"
                          :aria-checked="sandbox"
                          :disabled="store.loadingStatus.value"
                          @click="toggleSandbox()">
                          <icon-box class="acpOptionLeadIcon" :size="16" aria-hidden="true" />
                          <span class="acpOptionText">
                            <strong>终端沙盒</strong>
                            <span>命令在受限沙盒里运行，「自动」模式需要它 <code class="acpOptionFlag">--sandbox</code></span>
                          </span>
                          <icon-check v-if="sandbox" class="acpOptionCheck" :size="15" aria-hidden="true" />
                        </button>
                        <button
                          type="button"
                          role="switch"
                          class="acpOptionRow acpOptionWarn"
                          :aria-checked="fullAccess"
                          :disabled="store.loadingStatus.value"
                          @click="toggleFullAccess()">
                          <icon-shield-off class="acpOptionLeadIcon" :size="16" aria-hidden="true" />
                          <span class="acpOptionText">
                            <strong>完全访问</strong>
                            <span>不再询问，所有工具调用直接放行 <code class="acpOptionFlag">--dangerously-skip-permissions</code></span>
                          </span>
                          <icon-check v-if="fullAccess" class="acpOptionCheck" :size="15" aria-hidden="true" />
                        </button>
                      </div>
                    </template>
                  </div>
                </popoverPanel>
              </div>
            </div>
          </div>

          <!-- 右下角锚定发送/中止圆形按钮簇（与远程会话一致） -->
          <div class="harnessSendCluster">
            <actionButton
              v-if="busy && hasSendableDraft"
              class="sendButton stopButton"
              variant="brand"
              iconOnly
              compactTouch
              :aria-label="stopLabel"
              :title="stopLabel"
              @click="store.cancelTurn(session!.sessionId)">
              <icon-player-stop-filled :size="14" aria-hidden="true" />
            </actionButton>
            <actionButton
              class="sendButton"
              :variant="busy && !hasSendableDraft ? 'brand' : 'ink'"
              iconOnly
              compactTouch
              :disabled="slashMenuOrigin === 'empty' || (!busy && (store.loadingSession.value || switchingPlan || Boolean(sendBlock)))"
              :aria-label="sendButtonLabel"
              :title="sendButtonLabel"
              @click="onSendClusterClick">
              <icon-player-stop-filled v-if="busy && !hasSendableDraft" :size="14" aria-hidden="true" />
              <icon-terminal-2 v-else-if="shellDraft" :size="16" aria-hidden="true" />
              <icon-arrow-up v-else :size="16" aria-hidden="true" />
            </actionButton>
          </div>
        </div>

        <input
          ref="imageInputRef"
          type="file"
          :accept="imageAccept"
          class="acpHiddenInput"
          @change="onImageSelected" />
        <input
          ref="audioInputRef"
          type="file"
          accept="audio/*"
          class="acpHiddenInput"
          @change="onAudioSelected" />
      </div>
    </div>

    <modalDialog
      v-model="pathDialogOpen"
      :title="`设置 ${binaryName} 可执行路径`"
      width="440px"
      alignCenter>
      <div class="acpPathDialogBody">
        <div class="acpPathCurrent">
          <span class="acpPathLabel">当前生效路径</span>
          <code class="acpPathVal">{{ (status?.binaryPath || status?.agyPath) || "自动探测" }}</code>
        </div>
        <textInput
          v-model="pathDraft"
          size="small"
          :placeholder="`留空自动探测 PATH 中的 ${binaryName}`"
          :aria-label="`${binaryName} 可执行文件绝对路径`"
          @keydown.enter.prevent="applyPathSettings" />
      </div>
      <template #footer>
        <actionButton variant="ghost" size="small" @click="pathDialogOpen = false">取消</actionButton>
        <actionButton variant="ink" size="small" :disabled="store.loadingStatus.value" @click="applyPathSettings">保存</actionButton>
      </template>
    </modalDialog>

    <component
      :is="imageEditor"
      v-if="imageEditor && editingDraftImage"
      v-model:open="editingDraftImage.open"
      :src="editingDraftImage.src"
      :title="editingDraftImage.label"
      :directory="directory"
      saveLabel="更新附件"
      :onSave="saveEditedDraftImage"
      @close="editingDraftImage = null" />
  </div>
</template>

<script setup lang="ts">
import { computed, defineComponent, h, nextTick, onBeforeUnmount, onMounted, provide, reactive, ref, useId, watch, type Component } from "vue";
import type { SlashActionItem } from "@coda/contracts/agent/types";
import type {
  AcpConfigChoice,
  AcpConfigOption,
  AcpNotice,
  AcpPermissionRequest,
  AcpPromptAttachment,
  AcpSettingsUpdateRequest,
  KernelAction,
  KernelActionName,
} from "@coda/contracts/harnessAcp";
import { thinkingLevelLabels, thinkingLevels, type ThinkingLevel } from "@coda/contracts/modelReasoning";
import {
  IconArrowUp,
  IconAt,
  IconBook,
  IconBox,
  IconBrain,
  IconBrowser,
  IconCheck,
  IconChevronDown,
  IconChevronRight,
  IconGitFork,
  IconHistory,
  IconListCheck,
  IconLogin,
  IconLogout,
  IconMessages,
  IconMusic,
  IconPaperclip,
  IconPhoto,
  IconPlayerPause,
  IconPlayerPlay,
  IconPlayerStopFilled,
  IconPlus,
  IconShieldBolt,
  IconShieldCheck,
  IconShieldLock,
  IconShieldOff,
  IconShieldQuestion,
  IconServer,
  IconUsersGroup,
  IconSparkles,
  IconTarget,
  IconTerminal2,
  IconX,
} from "@tabler/icons-vue";
import { useHost, type HarnessFileDropEvent, type HarnessQuoteItem } from "../host";
import type { AcpSessionStore } from "./acpSession";
import { keepAcpDraft, keepAcpDraftIfEmpty, sameDraftSession, takeAcpDraft, type AcpDraft, type AcpDraftTarget } from "./acpDrafts";
import acpPermissionCard from "./acpPermissionCard.vue";
import kernelPanel from "./kernelPanel.vue";
import { findKernelCommand, goalBrief, goalLabels, goalProgress, kernelCommands, type KernelCommand, type KernelPage } from "./kernelCommands";
import acpPlanDock from "./acpPlanDock.vue";
import acpSubagent from "./acpSubagent.vue";
import { isTaskOpen, rowTask, taskMeta, useTaskClock } from "./acpTasks";
import acpQueueDock from "./acpQueueDock.vue";
import backToLatest from "../backToLatest.vue";
import sessionStart from "../sessionStart.vue";
import codexModelSetup from "./codexModelSetup.vue";
import dshGuide from "./dshGuide.vue";
import dshNoModels from "./dshNoModels.vue";
import { chosenModelIssue, createChoiceNamer, groupModelChoices, hasUsableModel, isEffortOption, isModelOption, modelIconName, parseModelValue } from "@coda/contracts/acpModels";
import { displayModelId } from "@coda/contracts/customModel";
import { offlineModelHint } from "@coda/contracts/modelCatalog";
import acpQuestionCard from "./acpQuestionCard.vue";
import { insertTextareaText, replaceTextareaText, useAutoGrowTextarea, useComposerExpand } from "../rows/composerExpand";
import { useBottomFollow } from "../rows/useBottomFollow";
import fileMentionMenu from "../fileMentionMenu.vue";
import { hasMention, useFileMention } from "./fileMention";
import harnessProgress from "../rows/harnessProgress.vue";
import { classifyToolStatus, inspectCurrentTurn, type HarnessProgressStatus } from "../rows/harnessProgress";
import { kernelRowSlotKey } from "../rows/kernelRowSlot";
import flowAsks from "../sessions/flowAsks.vue";
import { useStepAsks } from "../sessions/stepAsks";
import messageRows, { type MessageRowCapabilities } from "../rows/messageRows.vue";
import { subagentSlotKey } from "../rows/subagentSlot";
import quoteTray from "../rows/quoteTray.vue";
import { formatQuotedPrompt, maxAttachedQuotes, quoteDedupKey } from "../rows/quoteReply";
import { extractThinkingSnippet, formatTokens, toolTargetInfo, type RowMessage } from "../rows/toolMeta";

const props = defineProps<{
  directory: string;
  store: AcpSessionStore;
  switchable: boolean;
  slashActions: readonly SlashActionItem[];
}>();

const emit = defineEmits<{
  /** 这个内核现在用不了，回到内核选择页。 */
  chooseKernel: [];
  switchLocation: [];
  sessionCreated: [sessionId: string];
  /** 去设置的对应分类：`account`（登录 Coda 账号）或 `providers`（添加自定义供应商）。 */
  openSettings: [panel: "account" | "providers" | "kernels"];
}>();

const {
  remote,
  useWorkspaceFiles,
  toast,
  confirmDialog,
  components: { spinnerIcon, actionButton, dropdownMenu, dropdownItem, modalDialog, textInput, popoverPanel, thinkingSlider, modelIcon, kernelModelList, glowField, imageEditor },
} = useHost();

const rootRef = ref<HTMLElement>();
const scrollRef = ref<HTMLElement>();
const messageListRef = ref<HTMLElement>();
const composerRef = ref<HTMLElement>();
const textareaRef = ref<HTMLTextAreaElement>();
const imageInputRef = ref<HTMLInputElement>();
const audioInputRef = ref<HTMLInputElement>();
const fileMentionRef = ref<InstanceType<typeof fileMentionMenu>>();

const inputText = ref("");
const pathDraft = ref("");
const activeAuthMethod = ref("");
const pathDialogOpen = ref(false);
const modelPopOpen = ref(false);
const thinkingPopOpen = ref(false);
const modePopOpen = ref(false);
const usagePopOpen = ref(false);
const extraPopOpen = reactive<Record<string, boolean>>({});

const draggingAttachments = ref(false);
let attachmentDragDepth = 0;

// `mention`：由 @ 引用带上的附件在正文里对应的文字。
type DraftAttachment = { label: string; payload: AcpPromptAttachment; mention?: string };
const draftAttachments = ref<DraftAttachment[]>([]);
const draftQuotes = ref<HarnessQuoteItem[]>([]);
const continueFrom = ref<AcpDraft["continueFrom"]>();
const editingDraftImage = ref<{ open: boolean; index: number; src: string; label: string } | null>(null);

function openDraftImageEditor(index: number) {
  const item = draftAttachments.value[index];
  if (!item || item.payload.type !== "image") return;
  editingDraftImage.value = {
    open: true,
    index,
    src: `data:${item.payload.mimeType};base64,${item.payload.data}`,
    label: item.label,
  };
}

async function saveEditedDraftImage(payload: { blob: Blob; mimeType: string }) {
  const current = editingDraftImage.value;
  if (!current) return;
  const item = draftAttachments.value[current.index];
  if (!item || item.payload.type !== "image") return;
  const dataUrl = await new Promise<string>((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result || ""));
    reader.onerror = () => reject(reader.error ?? new Error("图片编码失败"));
    reader.readAsDataURL(payload.blob);
  });
  const base64 = dataUrl.includes(",") ? dataUrl.split(",")[1]! : dataUrl;
  item.payload = {
    ...item.payload,
    data: base64,
    mimeType: payload.mimeType || payload.blob.type || "image/png",
  };
}

const status = computed(() => props.store.status.value);
const issueDismissed = ref(false);
watch(() => [props.store.vendor, status.value?.binaryVersion, props.store.activeSession.value?.sessionId, props.store.activeSession.value?.compatibility?.protocolIssue] as const,
  (current, previous) => {
    if (current.some((value, index) => value !== previous[index])) issueDismissed.value = false;
  });
const browserToolkitEnabled = computed(() => status.value?.browserToolkit ?? true);
const session = computed(() => props.store.activeSession.value);
const stepAsks = useStepAsks();
// 供应商的界面名与可执行文件名：同一个会话视图按 `store.vendor` 显示对应文案。
const isGeneric = computed(() => props.store.vendor.startsWith("ext-"));
const isAgy = computed(() => props.store.vendor === "agy");
const isClaude = computed(() => props.store.vendor === "claude");
const isGrok = computed(() => props.store.vendor === "grok");
const isDsh = computed(() => props.store.vendor === "dsh");
const isCodex = computed(() => props.store.vendor === "codex");
const isBridgeSession = computed(() => (isGrok.value || isClaude.value) && Boolean(session.value?.router));
const canCreateBridgeSession = computed(() => (isGrok.value || isClaude.value) && status.value?.capabilities?.grokCodaModels);
const isGroupedModels = computed(() => isCodex.value || isDsh.value || isBridgeSession.value);
const isPresetPermissions = computed(() => !isAgy.value);
const vendorLabel = computed(() => props.store.label);
const binaryName = computed(() => props.store.vendor);
// 供应商能力（缺省当 agy 全有）：没有的部件（计划、提问表单、分叉、登录与退出登录等）不显示。
const features = computed(() => props.store.features.value);
const can = (name: KernelActionName) => features.value.actions.includes(name);
const awaitingClaudeAuth = computed(() => isClaude.value && !session.value && status.value?.authState === "unknown");
const needsLogin = computed(() => !isBridgeSession.value && features.value.auth
  && (status.value?.authState === "authRequired" || awaitingClaudeAuth.value));
// 会话里已有内容时失败原因只在输入框上方提示，不把可读的对话换成整页卡片；再发消息会重新启动内核。
const startBlocked = computed(() => Boolean(props.store.startError.value && !session.value?.messages.length));
const turnActive = computed(() => Boolean(busy.value || session.value?.pendingPermissions.length || session.value?.pendingElicitations.length));
const needsSetup = computed(() => {
  if (turnActive.value) return false;
  if (startBlocked.value) return true;
  if (!status.value) return props.store.loadingStatus.value;
  return !status.value.available || (isDsh.value && props.store.versionBlocked.value) || needsLogin.value;
});
const setupTitle = computed(() => status.value && !status.value.available
  ? `无法运行 ${binaryName.value}，请检查安装路径`
  : `无法连接 ${vendorLabel.value}`);
const setupReason = computed(() => (status.value && !status.value.available
  ? status.value.compatibility?.reason ?? status.value.error : props.store.startError.value) ?? "");

async function newSourceSession(codaModels: boolean) {
  modelPopOpen.value = false;
  if (!props.directory || props.store.loadingSession.value || !canCreateBridgeSession.value) return;
  if (!codaModels && status.value?.authState === "authRequired") {
    props.store.clearActiveDraft();
    return;
  }
  const draft = Object.values(props.store.openSessions).find(item =>
    item.directory === props.directory && Boolean(item.router) === codaModels
    && props.store.isDraft(item.sessionId) && !item.messages.length && !item.running,
  );
  if (draft) props.store.selectSession(draft.sessionId);
  const target = draft ?? await props.store.createSession(props.directory, codaModels);
  await nextTick();
  if (target && session.value?.sessionId === target.sessionId && modelOption.value) modelPopOpen.value = true;
}

async function retryLogin() {
  if (!props.directory || props.store.loadingSession.value) return;
  await props.store.createSession(props.directory);
}

function reportFailure() {
  const failure = props.store.failedTurn.value;
  if (failure) props.store.reportIssue?.(failure.operation ? "action" : "prompt", failure.operation ?? "prompt", failure.code);
}

async function retryStart() {
  await props.store.refreshStatus(true);
  await nextTick();
  // 登录状态由未知变为已登录时页面会补建草稿；dsh / codex 的登录状态可能一直没变，在这里补上。
  if (!isReady.value || status.value?.authState !== "authenticated" || !props.directory) return;
  if (props.store.activeSessionId.value || props.store.loadingSession.value) return;
  await props.store.createSession(props.directory);
}
// 不支持回合内追加输入（`dsh`）：回合进行中发的消息先排队，回合结束后自动发出。
const steeringQueued = computed(() => !features.value.steering);
// 回合进行中，或回合已结束但 agy 还有后台命令在跑、自己在接着输出。
const busy = computed(() => Boolean(session.value?.running || session.value?.background));
const forkingMessageId = ref<string>();
const rowCapabilities = computed<MessageRowCapabilities>(() => ({
  userCopy: true,
  assistantCopy: true,
  assistantFork: features.value.fork && status.value?.capabilities?.fork ? "latest" : false,
}));

async function onForkMessage(msg: RowMessage) {
  const current = session.value;
  if (!current || busy.value || props.store.loadingSession.value || forkingMessageId.value) return;
  forkingMessageId.value = msg.id;
  try {
    await props.store.forkSession(current.sessionId);
  } finally {
    forkingMessageId.value = undefined;
  }
}
const liveTps = computed(() => (busy.value ? props.store.liveTps(session.value?.sessionId) : null));
const isReady = computed(() => Boolean(
  status.value?.available
  && !startBlocked.value
  && !needsLogin.value
  && !props.store.versionBlocked.value,
));
const turnProgress = computed(() => {
  const current = session.value;
  if (!current || (!busy.value && !current.pendingPermissions.length && !current.pendingElicitations.length)) {
    return { toolCount: 0, runningTool: undefined, lastPart: undefined, turnStartedAt: undefined };
  }
  return inspectCurrentTurn(current.messages, Boolean(!current.running && current.background));
});
const progressStatus = computed<HarnessProgressStatus | null>(() => {
  const current = session.value;
  if (!current) return null;
  if (current.pendingPermissions.length) return { kind: "asking", text: "等你授权…" };
  if (current.pendingElicitations.length) return { kind: "asking", text: openQuestions.value.length ? "等你回答…" : "等你看计划…" };
  if (!busy.value) return null;
  if (current.retry) {
    const { attempt, max, message } = current.retry;
    return { kind: "thinking", text: [`请求失败，正在重试 ${attempt}${max ? `/${max}` : ""}`, message].filter(Boolean).join(" · ") };
  }
  if (current.focus) return { kind: "thinking", text: current.focus };
  const { runningTool, lastPart } = turnProgress.value;
  if (runningTool) {
    const base = classifyToolStatus(runningTool);
    const target = toolTargetInfo(runningTool, current.directory || props.directory, taskName).text;
    if (target) {
      const compactTarget = target.length > 36 ? `${target.slice(0, 36)}…` : target;
      return { kind: base.kind, text: `${base.text.replace(/…+$/, "")} · ${compactTarget}` };
    }
    return base;
  }
  if (!current.running && current.background) return { kind: "running", text: "正在后台执行…" };
  if (lastPart?.type === "notice" && lastPart.running) return { kind: "running", text: `${lastPart.text.replace(/…+$/, "")}…` };
  if (lastPart?.type === "text" && lastPart.text) return { kind: "writing", text: "正在回复…" };
  if (lastPart?.type === "thinking" && lastPart.text) {
    const snippet = extractThinkingSnippet(lastPart.text);
    if (snippet?.text) {
      const compact = snippet.text.length > 44 ? `${snippet.text.slice(0, 44)}…` : snippet.text;
      return { kind: "thinking", text: compact };
    }
  }
  return { kind: "thinking", text: "正在思考…" };
});

const stopReasonNotice = computed<{ text: string; tone: "warning" | "muted" } | null>(() => {
  const reason = session.value?.stopReason;
  if (!reason || reason === "end_turn") return null;
  if (reason === "max_tokens") return { text: "已达到单轮输出长度上限，可继续发送消息续写。", tone: "warning" };
  if (reason === "max_turn_requests") return { text: "已达到单轮最大步骤次数上限，可发送消息继续。", tone: "warning" };
  if (reason === "refusal") return { text: "模型拒绝了本次请求。", tone: "warning" };
  if (reason === "cancelled") return { text: "已停止生成", tone: "muted" };
  return null;
});

const ringCircumference = 2 * Math.PI * 7;
const hasUsageInfo = computed(() => Boolean(
  (session.value?.contextUsage && session.value.contextUsage.size > 0)
  || session.value?.usage?.totalTokens,
));
const contextPercent = computed(() => {
  const ctx = session.value?.contextUsage;
  if (!ctx || ctx.size <= 0) return 0;
  return Math.min(100, Math.max(0, (ctx.used / ctx.size) * 100));
});
const contextRingColor = computed(() =>
  contextPercent.value >= 90 ? "var(--uiDangerIcon)" : contextPercent.value >= 75 ? "var(--uiWarningIcon)" : "var(--uiBrand)",
);
const contextRingOffset = computed(() =>
  ringCircumference * (1 - Math.min(100, contextPercent.value) / 100),
);
const contextUsageAriaLabel = computed(() => {
  const ctx = session.value?.contextUsage;
  if (ctx && ctx.size > 0) return `上下文用量 ${contextPercent.value.toFixed(1)}%（${ctx.used.toLocaleString()} / ${ctx.size.toLocaleString()} tok）`;
  const total = session.value?.usage?.totalTokens;
  return total ? `本会话累计 ${formatTokens(total)} tok` : "查看上下文用量";
});
const cacheHitSuffix = computed(() => {
  const usage = session.value?.usage;
  if (!usage || !usage.cachedReadTokens) return "";
  const totalIn = usage.inputTokens + usage.cachedReadTokens;
  if (totalIn <= 0) return "";
  return `（命中 ${((usage.cachedReadTokens / totalIn) * 100).toFixed(0)}%）`;
});
const activeTierName = computed(() => session.value?.tier?.name || status.value?.tier?.name || "");

const configOptions = computed<AcpConfigOption[]>(() => {
  const options = session.value?.configOptions ?? [];
  if (!isGeneric.value) return options;
  return options.filter(option => option.category !== "mode" && option.id !== "mode" && (isModelOption(option) || isEffortOption(option)));
});
const modelOption = computed(() => configOptions.value.find(opt => opt.id === "model" || opt.category === "model"));
const canAttachAudio = computed(() => {
  const caps = status.value?.promptCapabilities;
  return caps?.audio && (!isCodex.value || caps.audioModels?.includes(modelOption.value?.currentValue ?? ""));
});
const thinkingOption = computed(() => configOptions.value.find(isEffortOption));
const modeOption = computed(() => configOptions.value.find(opt => opt.id === "mode" || (opt.category === "mode" && opt.id !== "collaborationMode")));
// `dsh` / `codex` 的计划模式开关；`agy` 的「规划」在权限菜单里。
const planOption = computed(() => configOptions.value.find(opt => opt.id === "collaborationMode"));
const planning = computed(() => planOption.value?.currentValue === "plan");
const extraConfigOptions = computed(() =>
  configOptions.value.filter(opt => ![modelOption.value, thinkingOption.value, modeOption.value, planOption.value].includes(opt)),
);

const codexLoginNeeded = computed(() => isCodex.value && !status.value?.capabilities?.logout);
// 模型弹层分区：用来判断所选模型是否已不在 Coda 目录、会话里还有没有能选的模型（`dsh` / `codex`）。
const modelSections = computed(() =>
  isGroupedModels.value && modelOption.value
    ? groupModelChoices(
        modelOption.value,
        session.value?.router,
        props.store.vendor,
        codexLoginNeeded.value,
      )
    : [],
);
const currentModelIssue = computed(() => modelOption.value && chosenModelIssue(modelOption.value, modelSections.value));
const noUsableModels = computed(() =>
  isGroupedModels.value
  && isReady.value
  && Boolean(session.value)
  && !props.store.loadingSession.value
  && !hasUsableModel(modelSections.value),
);
const modelNamer = computed(() => modelOption.value && createChoiceNamer(modelOption.value));
const currentModelText = computed(() => {
  if (isBridgeSession.value && !modelOption.value?.currentValue) return "重新选择模型";
  return currentModelIssue.value?.gone ? offlineModelHint : modelNamer.value?.(modelOption.value!.currentValue).text ?? "";
});
/** 子代理用的模型只有编号，不带来源：先对回模型列表，找不到按编号写。 */
const modelName = (id: string) => {
  const choices = modelOption.value?.options ?? [];
  const choice = choices.find(({ value }) => parseModelValue(value)?.model === id) ?? choices.find(({ value }) => modelIconName(value) === id);
  return choice ? modelNamer.value!(choice.value).text : displayModelId(id);
};

function recheckModels() {
  if (session.value) void props.store.refreshCatalog(session.value.sessionId);
}

// 打开模型弹层时顺带让后端重算一次模型目录（`dsh` / `codex`）。
watch(modelPopOpen, open => {
  if (open && isGroupedModels.value && session.value) void props.store.refreshCatalog(session.value.sessionId);
});

function onCodexQuickLogin() {
  modelPopOpen.value = false;
  void onAuthenticate("chatgpt");
}

function openAuthChallengeUrl() {
  const url = props.store.authChallenge.value?.authUrl || props.store.authChallenge.value?.verificationUrl;
  if (url) void useHost().remote.openExternal(url).catch(() => undefined);
}

function onOpenSettings(panel: "account" | "providers" | "kernels") {
  modelPopOpen.value = false;
  emit("openSettings", panel);
}

// 排队中的消息（按会话）：撤回填回输入框，删除直接丢弃，暂停后可手动继续发送。
const queuedItems = computed(() => (session.value ? props.store.queuedPrompts(session.value.sessionId) : []));
const queuePause = computed(() => (session.value ? props.store.queuePauses[session.value.sessionId] : undefined));

function onWithdrawQueued(id: string) {
  const sessionId = session.value?.sessionId;
  const item = sessionId ? props.store.takeQueued(sessionId, id) : undefined;
  if (!item) return;
  if (props.store.disposed.value) {
    // 取走最后一条会触发登记刷新。先存到工程草稿，原内核没有历史回放时也可取回。
    const target = { ...draftTarget.value, sessionId: "", fresh: true };
    const existing = takeAcpDraft(target);
    keepAcpDraft(target, {
      text: [item.draft.text, existing?.text].filter(Boolean).join("\n\n"),
      attachments: [...item.draft.attachments, ...(existing?.attachments ?? [])],
      quotes: [...(item.draft.quotes ?? []), ...(existing?.quotes ?? [])],
      continueFrom: existing?.continueFrom ?? item.draft.continueFrom,
    });
    toast.info(`已撤回到当前工程的 ${vendorLabel.value} 新对话草稿`);
    return;
  }
  inputText.value = inputText.value.trim() ? `${item.draft.text.trimEnd()}\n\n${inputText.value}` : item.draft.text;
  draftAttachments.value = [...item.draft.attachments, ...draftAttachments.value];
  draftQuotes.value = [...(item.draft.quotes ?? []).map(quote => ({ ...quote })), ...draftQuotes.value].slice(0, maxAttachedQuotes);
  expandComposer(true);
  void nextTick(() => textareaRef.value?.focus());
}

function onRemoveQueued(id: string) {
  const sessionId = session.value?.sessionId;
  if (sessionId) props.store.takeQueued(sessionId, id);
}

function onResumeQueue() {
  const sessionId = session.value?.sessionId;
  if (sessionId) props.store.resumeQueue(sessionId);
}

const validThinkingSet = new Set<string>(thinkingLevels);

function normalizeThinkingLevel(raw: string): ThinkingLevel | null {
  const key = raw.trim().toLowerCase().replace(/[\s-]+/g, "_");
  if (validThinkingSet.has(key)) return key as ThinkingLevel;
  if (key === "none" || key === "disabled" || key === "false") return "off";
  if (key === "min") return "minimal";
  if (key === "med" || key === "normal" || key === "default") return "medium";
  if (key === "very_high" || key === "extra_high") return "xhigh";
  return null;
}

// 强度选项里的空值项（dsh 的 "Provider default"）对应滑块的「默认」位置：不参与档位判断，选中时原样发回空值。
const thinkingSliderState = computed(() => {
  const opt = thinkingOption.value;
  if (!opt || !opt.options.length) return null;
  const levels: ThinkingLevel[] = [];
  const levelToRaw = new Map<ThinkingLevel, string>();
  let defaultRaw: string | undefined;
  for (const choice of opt.options) {
    if (!choice.value.trim()) {
      defaultRaw = choice.value;
      continue;
    }
    const normalized = normalizeThinkingLevel(choice.value);
    if (!normalized || levelToRaw.has(normalized)) return null;
    levels.push(normalized);
    levelToRaw.set(normalized, choice.value);
  }
  if (!levels.length) return null;
  const current = !opt.currentValue.trim() && defaultRaw !== undefined
    ? ""
    : (normalizeThinkingLevel(opt.currentValue) ?? levels[0] ?? "medium");
  return { levels, current, levelToRaw, defaultRaw };
});

async function onCommitThinkingLevel(level: string) {
  const opt = thinkingOption.value;
  const state = thinkingSliderState.value;
  if (!opt || !state) return;
  const raw = level === "" ? state.defaultRaw : state.levelToRaw.get(level as ThinkingLevel);
  if (raw === undefined || raw === opt.currentValue) return;
  await onChangeConfig(opt.id, raw);
}

const primaryAuthMethods = computed(() => {
  const list = status.value?.authMethods ?? [];
  if (list.length || !isAgy.value) return list;
  return [
    { id: "oauth-personal", name: "Log in with Google", description: "" },
    { id: "oauth-business", name: "Log in with Gemini Enterprise", description: "" },
  ];
});
const primaryOauthMethod = computed(() =>
  primaryAuthMethods.value.find(m => m.id === "oauth-personal") ?? primaryAuthMethods.value[0],
);
const secondaryAuthMethods = computed(() =>
  primaryAuthMethods.value.filter(m => m.id !== primaryOauthMethod.value?.id),
);

// —— 内核自己的功能（`dsh` / `codex`，按 `features.actions` 列出）——

const nativeCommands = computed(() => kernelCommands(features.value.actions));
const plusCommands = computed(() => nativeCommands.value.filter(item => item.name === "review" || item.name === "goal"));

let pageSerial = 0;
const openPage = ref<{ serial: number; sessionId: string; page: KernelPage; seed: string }>();
watch(() => [props.directory, session.value?.sessionId, session.value?.codexWriterBusy], () => { openPage.value = undefined; });

/** 当前会话，没有就建一个；途中换了工程或会话时为空。 */
async function ensureSession() {
  const directory = props.directory;
  const current = session.value ?? await props.store.createSession(directory);
  return current && props.directory === directory && current.sessionId === props.store.activeSessionId.value ? current : undefined;
}

/** 直接执行一项内核操作；失败时提示原因，返回是否成功。 */
async function act(action: KernelAction): Promise<boolean> {
  const current = await ensureSession();
  if (!current) return false;
  try {
    const { note } = await props.store.kernelAction(current.sessionId, action);
    if (note) toast.success(note);
    return true;
  } catch (error) {
    toast.error(error instanceof Error && error.message ? error.message : "没有成功，请重试");
    return false;
  }
}

async function openKernelPage(page: KernelPage, seed = ""): Promise<boolean> {
  if (props.store.loadingSession.value) return false;
  const current = await ensureSession();
  if (!current) return false;
  // 刚建好会话时，等上面的监听先收起旧面板。
  await nextTick();
  openPage.value = { serial: ++pageSerial, sessionId: current.sessionId, page, seed };
  return true;
}

/** 返回是否已经执行或打开了面板。 */
async function runCommand({ name }: KernelCommand, seed = ""): Promise<boolean> {
  if (name !== "compact") return openKernelPage(name, seed);
  if (!session.value?.messages.length) {
    toast.info("还没有可以压缩的内容");
    return true;
  }
  pinToBottom();
  return act({ action: "compact" });
}

const allShortcuts = computed(() => {
  if (!nativeCommands.value.length) return [];
  return [
    { name: "plan", title: planning.value ? "退出计划模式" : "计划模式", available: Boolean(planOption.value && !session.value?.running), run: () => { void setPlanMode(!planning.value); } },
    { name: "model", title: "切换模型", available: Boolean(modelOption.value), run: () => { modelPopOpen.value = true; } },
    { name: "permissions", title: "调整权限", available: Boolean(modeOption.value && !permissionLocked.value), run: () => { modePopOpen.value = true; } },
    { name: "status", title: "查看上下文用量", available: hasUsageInfo.value, run: () => { usagePopOpen.value = true; } },
    { name: "fork", title: "分叉当前对话", available: Boolean(!busy.value && session.value?.messages.length && features.value.fork), run: () => onPlusCommand("fork") },
  ];
});
const shortcuts = computed(() => allShortcuts.value.filter(item => item.available));

/** 技能填进输入框，等主人接着写要做什么。 */
function onUseSkill(text: string) {
  openPage.value = undefined;
  inputText.value = `${text} ${inputText.value}`;
  focusInput();
}

const switchingPlan = ref(false);
async function setPlanMode(on: boolean): Promise<boolean> {
  const current = session.value;
  if (!current || !planOption.value || switchingPlan.value) return false;
  switchingPlan.value = true;
  try {
    return await props.store.setConfig(current.sessionId, planOption.value.id, on ? "plan" : "default");
  } finally {
    switchingPlan.value = false;
  }
}

/** 整条输入就是一项内核功能（`/goal …`、`codex` 的 `!命令`）时返回执行它的函数，否则照常当消息发；执行时返回是否成功。 */
function typedCommand(line: string): (() => Promise<boolean>) | undefined {
  if (shellDraft.value) {
    return () => {
      pinToBottom();
      return act({ action: "shell", command: line.slice(1).trim() });
    };
  }
  const [, name, text = ""] = /^\/([a-z]+)(?:\s+([\s\S]*))?$/.exec(line) ?? [];
  const own = findKernelCommand(name, nativeCommands.value);
  if (own) return !text || own.takesText ? () => runCommand(own, text) : undefined;
  // 另一个内核才有的功能（如 `dsh` 里敲 `/mcp`）：当消息发出去，模型会自己去翻本机配置来回答。
  if (nativeCommands.value.length && findKernelCommand(name) && !session.value?.commands?.some(cmd => cmd.name === name)) {
    return async () => {
      toast.info(`${vendorLabel.value} 没有 /${name}`);
      return false;
    };
  }
  const shortcut = allShortcuts.value.find(item => item.name === name);
  if (!shortcut || (text && name !== "plan")) return undefined;
  return async () => {
    if (!shortcut.available) {
      toast.info(`现在还不能用 /${name}`);
      return false;
    }
    if (!text) {
      shortcut.run();
      return true;
    }
    // `/plan 要做的事`：换到计划模式再发。等待时切走了的，文字留给原来的会话。
    const target = draftTarget.value;
    if (!planning.value && !await setPlanMode(true)) return false;
    if (unmounted || !sameDraftSession(draftTarget.value, target)) {
      returnText(target, text);
      return true;
    }
    // 等待时又打的字先收起，发完放回。
    const typed = inputText.value;
    inputText.value = text;
    await submitDraft(false);
    if (typed) returnText(target, typed);
    return true;
  };
}

// —— 目标 ——

const goal = computed(() => session.value?.goal);
const goalStep = computed<{ label: string; icon: Component; action: KernelAction } | undefined>(() => {
  switch (goal.value?.status) {
    case undefined: return undefined;
    case "active": return { label: "暂停目标", icon: IconPlayerPause, action: { action: "changeGoal", status: "paused" } };
    case "complete": return { label: "清除目标", icon: IconX, action: { action: "clearGoal" } };
    default: return { label: "继续目标", icon: IconPlayerPlay, action: { action: "changeGoal", status: "active" } };
  }
});
const steppingGoal = ref(false);
async function stepGoal() {
  if (!goalStep.value || steppingGoal.value) return;
  steppingGoal.value = true;
  await act(goalStep.value.action);
  steppingGoal.value = false;
}

// —— 子代理与后台任务：消息流里的小块显示当前动作、结果与用量，点开看它自己的对话 ——

const tasks = computed(() => session.value?.tasks ?? []);
const taskByTool = computed(() => new Map(tasks.value.flatMap(task => (task.toolCallId ? [[task.toolCallId, task] as const] : []))));
const taskName = (id: string) => {
  const task = tasks.value.find(item => item.id === id);
  return task && (task.name || task.title);
};
const now = useTaskClock(() => tasks.value.some(isTaskOpen));
const subagentView = defineComponent({
  props: { agentId: { type: String, required: true }, running: Boolean, hidePrompt: Boolean },
  setup(viewProps) {
    return () => session.value && h(acpSubagent, { ...viewProps, store: props.store, sessionId: session.value.sessionId, directory: session.value.directory });
  },
});
// 本页按供应商重建，供应商不会中途变化；`agy` 不上报任务，只用工具调用自身的状态与输出。
if (!isAgy.value) {
  provide(subagentSlotKey, {
    agentOf: toolCallId => {
      const task = taskByTool.value.get(toolCallId);
      return task?.kind === "agent" ? task.id : undefined;
    },
    taskOf: toolCallId => {
      const task = taskByTool.value.get(toolCallId);
      // 只有在跑的跟着时钟走，已结束的不每秒重画。
      return task && rowTask(task, isTaskOpen(task) ? now.value : 0);
    },
    metaOf: toolCallId => {
      const task = taskByTool.value.get(toolCallId);
      return task ? taskMeta(task, isTaskOpen(task) ? now.value : 0, modelName) : [];
    },
    nameOf: taskName,
    view: subagentView,
  });
}

// —— 过程提示与计划卡上的操作 ——

/** 停下来的会话里，最后一条失败提示可以重试。 */
const retryable = computed(() => {
  if (busy.value) return undefined;
  const last = session.value?.messages.at(-1)?.parts?.findLast(part => part.type !== "notice" || part.kind === "error");
  return last?.type === "notice" ? last.id : undefined;
});
/** `codex` 的计划不提问：停在计划模式、最后一条回复里带着计划，就是在等主人决定。 */
const proposedPlan = computed(() => {
  const last = session.value?.messages.at(-1);
  if (busy.value || !planning.value || last?.role !== "assistant") return undefined;
  const part = last.parts?.findLast(item => item.type === "plan");
  return part?.type === "plan" ? part.id : undefined;
});
const planAsk = (planId: string) => session.value?.pendingElicitations.find(item => item.planId === planId);
const openQuestions = computed(() => {
  const asked = session.value?.pendingElicitations ?? [];
  if (!asked.some(item => item.planId)) return asked;
  const shown = new Set(session.value!.messages.flatMap(message => message.parts ?? []).flatMap(part => (part.type === "plan" ? [part.id] : [])));
  return asked.filter(item => !item.planId || !shown.has(item.planId));
});

/** 放行自动审核拦下的那一次操作：提示里只有开头，先让主人看完整内容。 */
async function overrule({ id, text, detail }: AcpNotice) {
  const whole = h("pre", { style: "max-height: 320px; margin: 0; overflow: auto; white-space: pre-wrap; overflow-wrap: anywhere; text-align: left; font-family: var(--uiFontMono); font-size: var(--uiFontLabel)" }, detail ? `${text}\n\n${detail}` : text);
  const agreed = await confirmDialog
    .confirm(whole, "放行这次操作？", { type: "warning", confirmButtonText: "放行", cancelButtonText: "取消" })
    .catch(() => null);
  return Boolean(agreed) && act({ action: "overrule", id });
}

provide(kernelRowSlotKey, {
  noticeAction(notice) {
    const sessionId = session.value?.sessionId;
    if (!sessionId) return undefined;
    if (notice.kind === "guard") {
      return notice.failed && can("overrule") ? { label: "放行", run: () => overrule(notice) } : undefined;
    }
    if (notice.id.startsWith("mcp-") && can("mcp")) return { label: "查看", run: () => openKernelPage("mcp") };
    return notice.id === retryable.value ? { label: "重试", run: () => props.store.retryTurn(sessionId) } : undefined;
  },
  planPending: planId => planId === proposedPlan.value || Boolean(planAsk(planId)),
  async decidePlan(planId, { decision, feedback }) {
    const current = session.value;
    if (!current) return false;
    const { setConfig, sendPrompt, replyElicit } = props.store;
    const target = draftTarget.value;
    const { sessionId } = current;
    const asked = planAsk(planId);
    if (asked) {
      const sent = await replyElicit(sessionId, asked.requestId, "accept", { decision, feedback });
      // `dsh` 只在继续规划时收留言，按计划执行时另发一条；没发出去的放回输入框。
      if (sent && decision === "approve" && feedback && !await sendPrompt(sessionId, feedback)) returnText(target, feedback);
      return sent;
    }
    if (decision === "revise") return sendPrompt(sessionId, feedback ?? "继续完善这份计划。");
    if (!planOption.value || !await setConfig(sessionId, planOption.value.id, "default")) return false;
    if (await sendPrompt(sessionId, ["按计划执行。", feedback].filter(Boolean).join("\n\n"))) return true;
    await setConfig(sessionId, planOption.value.id, "plan", { quiet: true });
    return false;
  },
});

// 工作流的第一个模板（harnessSessionToolkitDesign §6.6）：填进输入框，接着写要做什么再发。会话工具包关着，或自己就是子会话时开不了工作流。
const crossReviewShown = computed(() => (status.value?.sessionToolkit ?? true) && !session.value?.step);
function fillCrossReview() {
  const ask = "开工作流做交叉审查：一个会话写，另一个用不同模型的只读会话审查；你核对意见，有阻断问题就退回去改，改完再审，直到没有阻断问题。";
  fillPrompt(inputText.value.trim() ? ask : `${ask}\n\n要做的事：`, { append: true });
}

/** 选中即执行的带 `run`，其余把命令填进输入框。 */
type SlashOption = { key: string; name: string; description?: string; hint?: string; run?: () => void; desktop?: boolean };
const slashListId = useId();
const slashDismissed = ref(false);
// 从空输入框打开时，自动插入的 / 及其筛选词只用于菜单；Esc 回到进入前的空草稿。
const slashMenuOrigin = ref<"empty" | "draft">();
const bareSlash = /^\/([^\s/]*)$/;
const bareSkill = /^\$([^\s/]*)$/;
const commandPrefix = (cmd: SlashOption) => (isCodex.value && !cmd.run ? "$" : "/");
const activeSlashKey = ref("");
function commandRank(name: string, query: string) {
  const lower = name.toLowerCase();
  if (lower === query) return 0;
  return lower.startsWith(query) ? 1 : 2;
}

const matchingCommands = computed<SlashOption[]>(() => {
  const skill = isCodex.value && slashMenuOrigin.value !== "draft" && bareSkill.exec(inputText.value);
  const match = skill || bareSlash.exec(inputText.value);
  if ((!match && !slashMenuOrigin.value) || slashDismissed.value || fileMention.query.value !== undefined) return [];
  const query = match?.[1]?.toLowerCase() ?? "";
  const native = skill ? [] : [
    ...nativeCommands.value.map(item => ({ ...item, run: () => void runCommand(item) })),
    ...shortcuts.value.map(item => ({ ...item, aliases: undefined })),
    ...(crossReviewShown.value ? [{ name: "cross-review", title: "交叉审查", aliases: undefined, run: fillCrossReview }] : []),
  ];
  // 同名时用界面自己的那个；`codex` 的技能以 $ 开头，不会撞名。
  const taken = new Set(isCodex.value ? [] : native.map(item => item.name));
  const own = native
    .filter(item => [item.name, item.title, ...(item.aliases ?? [])].some(text => text.includes(query)))
    .map(item => ({ key: `kernel:${item.name}`, name: item.name, description: item.title, run: item.run }));
  const commands = (session.value?.commands ?? [])
    .filter(cmd => cmd.name.toLowerCase().includes(query) && !taken.has(cmd.name))
    .map(cmd => ({ ...cmd, key: `acp:${cmd.name}` }));
  const actions = (skill ? [] : props.slashActions)
    .filter(item => `${item.name} ${item.title} ${item.description} ${item.keywords}`.toLowerCase().includes(query))
    .map(item => ({ key: `action:${item.name}`, name: item.name, description: item.title, run: () => void item.run(), desktop: true }));
  return [...own, ...commands, ...actions].sort((a, b) => commandRank(a.name, query) - commandRank(b.name, query));
});
const activeSlashIndex = computed(() => Math.max(0, matchingCommands.value.findIndex(item => item.key === activeSlashKey.value)));
watch(inputText, value => {
  if (slashMenuOrigin.value !== "empty" || !bareSlash.test(value)) slashMenuOrigin.value = undefined;
  slashDismissed.value = false;
  activeSlashKey.value = "";
}, { flush: "sync" });

const fileMention = useFileMention(textareaRef, inputText);
// 从正文里删掉引用时，一并移除它带上的附件。
watch(inputText, text => {
  if (draftAttachments.value.some(item => item.mention && !hasMention(text, item.mention))) {
    draftAttachments.value = draftAttachments.value.filter(item => !item.mention || hasMention(text, item.mention));
  }
});

const hasQuoteReply = computed(() => draftQuotes.value.some(item => Boolean(item.reply?.trim())));
const hasSendableDraft = computed(() => Boolean(inputText.value.trim() || draftAttachments.value.length || hasQuoteReply.value));
/** `codex`：以 ! 开头的整条输入在本机当命令执行。 */
const shellDraft = computed(() =>
  can("shell") && /^\s*!\s*\S/.test(inputText.value) && !draftAttachments.value.length && !draftQuotes.value.length,
);
// dsh / codex 没有能用的模型、或所选模型已不在目录时发出去只会被后端 403：禁用发送并在输入框写明原因。
const sendBlock = computed(() => {
  if (props.store.disposed.value) return "内核登记已变更，请取回待发消息";
  if (session.value?.codexWriterBusy) return "只读历史，重新连接后可发送消息";
  if (!isGroupedModels.value || !isReady.value || !session.value || props.store.loadingSession.value) return "";
  if (noUsableModels.value) return session.value.router?.state === "pending" ? "正在连接 Coda 模型路由…" : "还没有可用的模型";
  if (isBridgeSession.value && !modelOption.value?.currentValue) return "原模型已不可用，请重新选择 Coda 模型";
  if (currentModelIssue.value) return currentModelIssue.value.reason;
  return "";
});
const canSend = computed(() =>
  Boolean(slashMenuOrigin.value !== "empty" && isReady.value && !props.store.loadingSession.value && !switchingPlan.value && hasSendableDraft.value && !sendBlock.value),
);

const hasDraftContent = computed(() => Boolean(hasSendableDraft.value || draftQuotes.value.length));
const hasAnyOpenPopover = computed(() =>
  fileMention.query.value !== undefined
  || pathDialogOpen.value
  || modelPopOpen.value
  || thinkingPopOpen.value
  || modePopOpen.value
  || usagePopOpen.value
  || Object.values(extraPopOpen).some(Boolean),
);
const {
  expanded: composerExpanded,
  overflowVisible: composerOverflowVisible,
  expand: expandComposer,
  collapseIfIdle: collapseComposerIfIdle,
  onPointerDown: onComposerPointerDown,
  onFocusIn: onComposerFocusIn,
  onFocusOut: onComposerFocusOut,
} = useComposerExpand({
  composerRef,
  textareaRef,
  keepOpen: () => hasDraftContent.value || Boolean(continueFrom.value) || hasAnyOpenPopover.value || matchingCommands.value.length > 0 || draggingAttachments.value,
  popoverOpen: () => hasAnyOpenPopover.value || matchingCommands.value.length > 0,
  disabled: () => props.store.loadingSession.value,
});

// 回合结束后仍在后台执行：停止会让 agy 结束它的后台命令。
const stopLabel = computed(() => (session.value?.running ? "停止生成" : "停止后台任务"));
const sendButtonLabel = computed(() => {
  if (busy.value && !hasSendableDraft.value) return stopLabel.value;
  if (shellDraft.value) return "在本机执行这条命令";
  if (sendBlock.value) return sendBlock.value;
  if (session.value?.running) return steeringQueued.value ? "加入排队，回合结束后自动发送" : "发送插话引导";
  return "发送消息";
});

const adjustTextareaHeight = useAutoGrowTextarea(textareaRef, inputText);

// 输入框草稿跟着会话走（见 acpDrafts.ts）：本组件只有一个输入框，换会话时存下旧会话的、换上新会话的。
// 按选中的会话 id 记：选中的会话还在载入（本页尚无内容）时也算它的，不把输入框当成新对话。
const draftTarget = computed<AcpDraftTarget>(() => {
  const sessionId = props.store.activeSessionId.value;
  const current = session.value;
  return {
    vendor: props.store.vendor,
    directory: current?.directory || props.directory,
    sessionId,
    grokCoda: isBridgeSession.value,
    fresh: !sessionId || (props.store.isDraft(sessionId) && !current?.messages.length),
  };
});

function keepInputDraft(target: AcpDraftTarget) {
  keepAcpDraft(target, {
    text: slashMenuOrigin.value === "empty" ? "" : inputText.value,
    attachments: [...draftAttachments.value],
    quotes: draftQuotes.value.map(item => ({ ...item })),
    continueFrom: continueFrom.value,
  });
}

function restoreInputDraft(target: AcpDraftTarget) {
  slashMenuOrigin.value = undefined;
  slashDismissed.value = false;
  activeSlashKey.value = "";
  const draft = takeAcpDraft(target);
  inputText.value = draft?.text ?? "";
  draftAttachments.value = draft?.attachments ?? [];
  draftQuotes.value = draft?.quotes?.map(item => ({ ...item })) ?? [];
  continueFrom.value = draft?.continueFrom;
}

watch(draftTarget, (next, previous) => {
  if (sameDraftSession(next, previous)) return;
  // 登录页尚无会话。首次选用模型桥时只移交接续记录，文字和附件留在各自来源。
  const continuation = !previous.sessionId && next.fresh && next.grokCoda
    && next.vendor === previous.vendor && next.directory === previous.directory
    ? continueFrom.value : undefined;
  if (continuation) continueFrom.value = undefined;
  keepInputDraft(previous);
  restoreInputDraft(next);
  if (continuation) continueFrom.value = continuation;
});

onMounted(() => restoreInputDraft(draftTarget.value));

function currentOptionLabel(opt: AcpConfigOption): string {
  return opt.options.find(item => item.value === opt.currentValue)?.name ?? opt.currentValue;
}

// dsh / codex 的强度选项：空值项显示「默认」，英文档位名（off / low / xhigh…）换成滑块用的中文档位名；其余原样。
function thinkingChoiceLabel(choice: AcpConfigChoice): string {
  if (!isGroupedModels.value) return choice.name;
  if (!choice.value.trim()) return "默认";
  const level = normalizeThinkingLevel(choice.value);
  return level && /^[a-z][a-z\s_-]*$/i.test(choice.name) ? thinkingLevelLabels[level] : choice.name;
}

const currentThinkingLabel = computed(() => {
  const opt = thinkingOption.value;
  if (!opt) return "";
  const hit = opt.options.find(item => item.value === opt.currentValue);
  return hit ? thinkingChoiceLabel(hit) : thinkingChoiceLabel({ value: opt.currentValue, name: opt.currentValue });
});

function shortThinkingLabel(raw: string): string {
  return raw.replace(/^Thinking\s*[-·:]?\s*/i, "").trim() || raw;
}

function isBroadMode(value: string): boolean {
  const v = value.toLowerCase();
  return v.includes("full") || v.includes("bypass") || v.includes("yolo");
}

// agy 会话模式的中文名与说明（取自 Antigravity CLI 官方文档）；不认识的模式照用 agy 给的名称与说明。
const modeCopies: Record<string, { label: string; description: string }> = {
  default: { label: "默认", description: "改文件前先审 Diff，运行命令前先询问" },
  "accept-edits": { label: "自动接受编辑", description: "工作区里的文件改动直接通过，运行命令仍会询问" },
  auto: { label: "自动", description: "编辑直接通过，命令在沙盒里运行，要出沙盒时由审查器判断；需终端沙盒与个人账号" },
  plan: { label: "规划", description: "先分析并列出步骤，再动手写代码" },
  // DeepSeek Harness / Codex 的权限预设；用户自定义的预设按后端给的名称显示。
  "read-only": { label: "只读", description: "只能读文件，写文件会被沙箱拦下" },
  "workspace-write": { label: "工作区可写", description: "工作区内读写与命令按规则执行，越界操作被沙箱拦下后再向你申请" },
  "workspace-auto": { label: "工作区自动放行", description: "工作区内读写与命令直接执行，不再逐次询问，仍受工作区沙箱约束" },
  "danger-full-access": { label: "完全访问", description: "不再限制也不再询问，工具调用直接执行" },
};

function modeCopy(choice: AcpConfigChoice): { label: string; description: string } {
  const known = modeCopies[choice.value];
  return { label: known?.label ?? choice.name, description: known?.description ?? choice.description ?? "" };
}

function modeIcon(value: string) {
  const v = value.toLowerCase();
  if (isBroadMode(v)) return IconShieldOff;
  if (v === "read-only") return IconShieldLock;
  if (v === "workspace-write") return IconShieldCheck;
  if (v === "workspace-auto") return IconShieldBolt;
  if (v === "plan") return IconListCheck;
  if (v === "auto") return IconShieldBolt;
  if (v.includes("auto") || v.includes("accept")) return IconShieldCheck;
  return IconShieldQuestion;
}

const sandbox = computed(() => Boolean(status.value?.sandbox));
// agy 的完全访问是进程启动参数；dsh / codex 的是会话权限预设。
const dshFullAccessPreset = "danger-full-access";
const fullAccess = computed(() =>
  isPresetPermissions.value ? modeOption.value?.currentValue === dshFullAccessPreset : Boolean(status.value?.fullAccess),
);
const dshPresetChoices = computed(() => modeOption.value?.options.filter(choice => choice.value !== dshFullAccessPreset) ?? []);
const dshFullAccessChoice = computed(() => modeOption.value?.options.find(choice => choice.value === dshFullAccessPreset));
const permissionWarn = computed(() => session.value?.codaToolsFull || fullAccess.value || isBroadMode(modeOption.value?.currentValue ?? ""));
const permissionLocked = computed(() => session.value?.step === "readOnly");
const permissionSummary = computed(() => session.value?.codaToolsFull
  ? nativePermissionSummary.value + " · Coda 工具完全访问"
  : nativePermissionSummary.value);
const nativePermissionSummary = computed(() => {
  const option = modeOption.value;
  const current = option?.options.find(choice => choice.value === option.currentValue);
  if (isPresetPermissions.value) return current ? modeCopy(current).label : `由 ${vendorLabel.value} 决定`;
  const mode = current ? modeCopy(current).label : "按 agy 本机规则";
  return fullAccess.value ? `完全访问（会话模式：${mode}）` : mode;
});

// 终端沙盒与完全访问是 agy 进程的启动参数：切换要重启 agy，之后把当前会话接回新进程。
async function restartAgy(patch: AcpSettingsUpdateRequest, title: string, message: string, confirmText: string, type: "warning" | "info") {
  modePopOpen.value = false;
  const running = props.store.busyIds.value.length > 0;
  const confirmed = await confirmDialog
    .confirm(running ? `${message}\n\n正在进行的回合与后台任务会被中断。` : message, title, {
      type,
      confirmButtonText: confirmText,
      cancelButtonText: "取消",
    })
    .catch(() => null);
  if (!confirmed) return;
  if (await props.store.saveSettings(patch)) await props.store.rebindAfterRestart(props.directory);
}

function toggleSandbox() {
  const next = !sandbox.value;
  void restartAgy(
    { sandbox: next },
    next ? "开启终端沙盒" : "关闭终端沙盒",
    next
      ? "开启后 agy 的终端命令在受限沙盒里运行（--sandbox）。切换会重启 agy，当前会话随后自动重新载入。"
      : "关闭后 agy 的终端命令不再受沙盒限制，「自动」模式也会不可用。切换会重启 agy，当前会话随后自动重新载入。",
    next ? "开启" : "关闭",
    "info",
  );
}

function toggleFullAccess() {
  const next = !fullAccess.value;
  void restartAgy(
    { fullAccess: next },
    next ? "开启完全访问？" : "关闭完全访问",
    next
      ? "开启后 agy 以 --dangerously-skip-permissions 运行：改文件、运行命令、联网等所有工具调用都直接放行，Coda 不再弹出授权卡，会话读过远端 VPS 内容后的提醒也不会出现；只有系统黑名单里的命令仍会被拦下。官方建议只在沙盒或可随时丢弃的环境里这样用。远程工具包需要主人授权的操作仍由 Coda 授权卡把关。切换会重启 agy，当前会话随后自动重新载入。"
      : "关闭后恢复逐项授权，agy 每次要改文件或运行命令都会先问你。切换会重启 agy，当前会话随后自动重新载入。",
    next ? "开启完全访问" : "关闭",
    next ? "warning" : "info",
  );
}

const changingTools = ref(false);
const toolModes = [{ value: "智能允许", full: false }, { value: "完全访问", full: true }];
async function pickToolAccess(full: boolean) {
  const current = session.value;
  if (!current || current.codaToolsFull === full || changingTools.value) return;
  changingTools.value = true;
  try {
    if (full && !await confirmDialog.confirm("本会话调用已开放的 Coda 工具时将跳过普通审批。", "开启工具完全访问？", { type: "warning" }).catch(() => false)) return;
    if (session.value !== current || busy.value) return;
    await props.store.setConfig(current.sessionId, "codaToolAccess", full ? "full" : "auto");
    modePopOpen.value = false;
  } finally {
    changingTools.value = false;
  }
}

async function pickDshPreset(value: string) {
  modePopOpen.value = false;
  const option = modeOption.value;
  const current = session.value;
  if (!current || !option || value === option.currentValue) return;
  await props.store.setConfig(current.sessionId, option.id, value);
}

const dshFullAccessWarning = () => "内核将直接执行命令和文件写入。Coda 工具授权单独设置。";

async function toggleDshFullAccess() {
  modePopOpen.value = false;
  const option = modeOption.value;
  const full = dshFullAccessChoice.value;
  const current = session.value;
  if (!current || !option || !full) return;
  if (fullAccess.value) {
    const back = dshPresetChoices.value.find(choice => choice.value === "workspace-write")
      ?? dshPresetChoices.value[0];
    if (back) await pickDshPreset(back.value);
    return;
  }
  const confirmed = await confirmDialog
    .confirm(dshFullAccessWarning(), "开启完全访问？", { type: "warning", confirmButtonText: "开启完全访问", cancelButtonText: "取消" })
    .catch(() => null);
  if (!confirmed) return;
  await props.store.setConfig(current.sessionId, option.id, full.value);
}

async function pickConfigOption(configId: string, value: string, kind: string) {
  if (kind === "model") modelPopOpen.value = false;
  else if (kind === "thinking") thinkingPopOpen.value = false;
  else if (kind === "mode") modePopOpen.value = false;
  else extraPopOpen[kind] = false;
  await onChangeConfig(configId, value);
}

function onPlusCommand(command: string | number) {
  expandComposer(false);
  const own = plusCommands.value.find(item => item.name === command);
  if (own) {
    void runCommand(own);
    return;
  }
  if (command === "image") {
    imageInputRef.value?.click();
    return;
  }
  if (command === "audio") {
    audioInputRef.value?.click();
    return;
  }
  if (command === "fork") {
    if (session.value) void props.store.forkSession(session.value.sessionId);
    return;
  }
  if (command === "loginCodex") {
    void onAuthenticate("chatgpt");
    return;
  }
  if (command === "logout") {
    void onLogout();
    return;
  }
  if (command === "file") {
    void nextTick(fileMention.open);
    return;
  }
  if (command === "slash") {
    if (!inputText.value) {
      inputText.value = "/";
      slashMenuOrigin.value = "empty";
    } else if (slashMenuOrigin.value !== "empty") {
      slashMenuOrigin.value = "draft";
    }
    slashDismissed.value = false;
    activeSlashKey.value = "";
    void nextTick(() => textareaRef.value?.focus());
    return;
  }
  if (command === "binaryPath") {
    pathDraft.value = status.value?.configuredPath ?? "";
    pathDialogOpen.value = true;
    return;
  }
  if (command === "remoteToolkit") void toggleRemoteToolkit();
  if (command === "workspaceToolkit") void toggleWorkspaceToolkit();
  if (command === "browserToolkit") void toggleBrowserToolkit();
  if (command === "memoryToolkit") void toggleMemoryToolkit();
  if (command === "sessionToolkit") void toggleSessionToolkit();
}

// 工程记忆（`coda-memory`）：让内核读写这个工程的记忆，同样只影响之后新建或载入的会话。
function toggleMemoryToolkit() {
  return props.store.saveSettings({ memoryToolkit: !(status.value?.memoryToolkit ?? true) });
}

// 会话互通（`coda-sessions`）：让内核读取其他 Harness 会话、给它们发消息，同样只影响之后新建或载入的会话。
function toggleSessionToolkit() {
  return props.store.saveSettings({ sessionToolkit: !(status.value?.sessionToolkit ?? true) });
}

// 受控浏览器工具包注入（`coda-browser`）：只影响之后新建或载入的会话；调用后自动触发会话污点护栏，
// 会话内嵌小窗展示实时画面、点击可在右侧边栏打开「浏览器」栏。
function toggleBrowserToolkit() {
  return props.store.saveSettings({ browserToolkit: !browserToolkitEnabled.value });
}

// Coda for Work 协作空间工具包注入（workWorkspaceToolkitDesign §6）：同样只影响之后新建或载入的会话；
// 删除、公开分享、开启调研等高风险操作在 Coda 桌面弹卡确认，Work 未下载时不注入。
function toggleWorkspaceToolkit() {
  return props.store.saveSettings({ workspaceToolkit: !status.value?.workspaceToolkit });
}

// 远程 VPS 工具包注入（A-D11）：只影响之后新建或载入的会话，已打开的会话保持原样；需授权的操作在 Coda 弹卡确认。
function toggleRemoteToolkit() {
  return props.store.saveSettings({ remoteToolkit: !status.value?.remoteToolkit });
}

function resetDrag() {
  attachmentDragDepth = 0;
  draggingAttachments.value = false;
}

function onDragEnter(event: DragEvent) {
  if (!status.value?.promptCapabilities?.image || !event.dataTransfer?.types.includes("Files")) return;
  attachmentDragDepth += 1;
  onDragOver(event);
}

function onDragOver(event: DragEvent) {
  if (!status.value?.promptCapabilities?.image || !event.dataTransfer?.types.includes("Files")) return;
  event.preventDefault();
  event.stopPropagation();
  draggingAttachments.value = true;
  event.dataTransfer.dropEffect = "copy";
}

function onDragLeave(event: DragEvent) {
  if (!attachmentDragDepth) return;
  event.stopPropagation();
  if (--attachmentDragDepth === 0) resetDrag();
}

function onDropFiles(event: DragEvent) {
  resetDrag();
  if (!status.value?.promptCapabilities?.image) return;
  const files = Array.from(event.dataTransfer?.files ?? []).filter(file => file.type.startsWith("image/"));
  if (!files.length) return;
  event.preventDefault();
  event.stopPropagation();
  for (const file of files) readImageFile(file);
  expandComposer(true);
}

const imageMimeByExt: Record<string, string> = {
  png: "image/png",
  jpg: "image/jpeg",
  jpeg: "image/jpeg",
  gif: "image/gif",
  webp: "image/webp",
  bmp: "image/bmp",
  avif: "image/avif",
  apng: "image/apng",
  svg: "image/svg+xml",
  ico: "image/x-icon",
};

function isShellDropTarget(event: HarnessFileDropEvent): boolean {
  if (!isReady.value || !status.value?.promptCapabilities?.image || !rootRef.value) return false;
  const ratio = window.devicePixelRatio || 1;
  const element = document.elementFromPoint(event.x / ratio, event.y / ratio);
  return Boolean(element && rootRef.value.contains(element));
}

async function attachDroppedPaths(paths: string[]) {
  if (!status.value?.promptCapabilities?.image) return;
  const target = draftTarget.value;
  const workspaceDir = target.directory;
  if (!workspaceDir) return;
  const files = useWorkspaceFiles(workspaceDir);
  if (!files.importLocal) return;
  let added = 0;
  for (const rawPath of paths) {
    if (unmounted || !sameDraftSession(draftTarget.value, target)) return;
    const name = rawPath.split(/[\\/]/).filter(Boolean).pop() ?? rawPath;
    const ext = name.includes(".") ? name.split(".").pop()!.toLowerCase() : "";
    const imgMime = imageMimeByExt[ext];
    if (!imgMime) continue;
    const tempDir = `codaDropTmp-${crypto.randomUUID()}`;
    let created = false;
    try {
      await files.mkdir(tempDir);
      created = true;
      const copied = await files.importLocal(rawPath, `${tempDir}/${crypto.randomUUID()}.${ext}`);
      if (!copied.size || copied.size > 12 * 1024 * 1024) {
        toast.error(copied.size > 12 * 1024 * 1024 ? "图片超过 12 MiB 上限" : `无法读取图片：${name}`);
        continue;
      }
      const buf = await files.read(copied.path);
      if (unmounted || !sameDraftSession(draftTarget.value, target)) return;
      readImageFile(new File([buf], name, { type: imgMime }));
      added += 1;
    } catch {
      if (!unmounted) toast.error(`无法读取图片：${name}`);
    } finally {
      if (created) await files.remove(tempDir, true).catch(() => {});
    }
  }
  if (added > 0) expandComposer(true);
}

let shellDropPaths: string[] = [];

function handleShellFileDrop(event: HarnessFileDropEvent) {
  if (event.phase === "enter") shellDropPaths = event.paths;
  if (event.phase === "leave") {
    shellDropPaths = [];
    resetDrag();
    return;
  }
  if (event.phase === "drop") {
    const hit = isShellDropTarget(event);
    const paths = event.paths.length ? event.paths : shellDropPaths;
    shellDropPaths = [];
    resetDrag();
    if (hit && paths.length) void attachDroppedPaths(paths);
    return;
  }
  draggingAttachments.value = isShellDropTarget(event);
}

let stopFileDrop: (() => void) | undefined;
const navUa = typeof navigator !== "undefined" ? `${navigator.platform ?? ""} ${navigator.userAgent ?? ""}` : "";
const isLinux = !/mac|win|android|iphone|ipad|ipod/i.test(navUa) && /linux|x11/i.test(navUa);
const searchParams = typeof window !== "undefined" ? new URLSearchParams(window.location.search) : undefined;
const isLinuxWindow = isLinux && searchParams?.get("desktop") === "1" && searchParams.get("remote") !== "1";

onMounted(() => {
  if (isLinuxWindow) {
    stopFileDrop = remote?.onFileDrop?.(handleShellFileDrop);
  }
});

function onSendClusterClick() {
  if (busy.value && session.value && !hasSendableDraft.value) {
    void props.store.cancelTurn(session.value.sessionId);
    return;
  }
  if (!composerExpanded.value) {
    expandComposer(true);
    return;
  }
  void onSubmit();
}

let unmounted = false;

onBeforeUnmount(() => {
  unmounted = true;
  stopFileDrop?.();
  stopFileDrop = undefined;
  keepInputDraft(draftTarget.value);
});

watch(
  status,
  next => {
    if (!next) return;
    pathDraft.value = next.configuredPath ?? "";
  },
  { immediate: true },
);

// 贴底跟随（与远程 TUI 内核一致）：点进或切换会话默认滚到最底展示最新消息；
// 停在底部附近时回复、思考、工具步骤与权限卡增高自动跟随，往上滚立即解除跟随。
const { following, scrollToEnd, pinToBottom, onScroll } = useBottomFollow({
  scrollRef,
  contentRef: messageListRef,
});

watch(
  () => [props.store.activeSessionId.value, session.value?.sessionId] as const,
  () => {
    pinToBottom();
  },
  { immediate: true, flush: "post" },
);

watch(
  () => props.store.loadingSession.value,
  (loading, previous) => {
    if (!loading && previous && following.value) pinToBottom();
  },
  { flush: "post" },
);

watch(
  () => [
    session.value?.messages.length,
    session.value?.pendingPermissions.length,
    session.value?.pendingElicitations.length,
    stepAsks.value.length,
    busy.value,
  ] as const,
  () => {
    if (following.value) scrollToEnd();
  },
  { flush: "post" },
);

function authMethodLabel(id: string, fallback: string): string {
  if (id === "grok.com") return "登录 Grok Build";
  if (id === "oauth-personal") return "使用 Google 登录";
  if (id === "oauth-business") return "使用 Gemini Enterprise 登录";
  if (id === "terminal-login") return "终端贴码登录";
  if (id === "gemini-api-key") return "使用 GEMINI_API_KEY";
  if (id === "chatgpt") return "使用 ChatGPT 登录";
  if (id === "chatgptDeviceCode") return "使用设备码登录";
  return fallback;
}

function authMethodShortLabel(id: string, fallback: string): string {
  if (id === "oauth-business") return "Gemini Enterprise";
  if (id === "terminal-login") return "终端贴码登录";
  if (id === "gemini-api-key") return "GEMINI_API_KEY";
  if (id === "chatgptDeviceCode") return "设备码登录";
  return fallback;
}

async function onAuthenticate(methodId: string) {
  activeAuthMethod.value = methodId;
  const ok = await props.store.authenticate(methodId);
  activeAuthMethod.value = "";
  if (ok && props.directory) {
    void props.store.loadDirectorySessions(props.directory);
  }
}

async function onLogout() {
  const confirmed = await confirmDialog
    .confirm(`退出后需要重新完成官方登录才能继续使用本机 ${vendorLabel.value} 账号模型。`, `退出 ${vendorLabel.value} 账号`, {
      type: "warning",
      confirmButtonText: "退出登录",
      cancelButtonText: "取消",
    })
    .catch(() => null);
  if (!confirmed) return;
  await props.store.logout();
}

async function applyPathSettings() {
  const path = pathDraft.value.trim();
  await props.store.saveSettings(isAgy.value ? { agyPath: path } : { path });
  pathDialogOpen.value = false;
  if (props.directory && status.value?.available && status.value.authState === "authenticated") {
    void props.store.loadDirectorySessions(props.directory);
  }
}

let answeredAt = 0;
/** 答完一张授权卡或提问卡，下一张会移到同一位置：双击的第二下不算数。工作流各步的卡接在后面，一起算。 */
function repeated(): boolean {
  const now = Date.now();
  if (now - answeredAt < 500) return true;
  answeredAt = now;
  return false;
}

/** 不给选项就是取消。 */
function answerPermission(store: AcpSessionStore, sessionId: string, perm: AcpPermissionRequest, optionId?: string) {
  if (repeated()) return;
  void store.replyPermission(sessionId, perm.requestId, optionId, !optionId);
}

async function answerQuestion(store: AcpSessionStore, sessionId: string, requestId: string, action: "accept" | "decline", content?: Record<string, unknown>) {
  if (repeated()) return;
  await store.replyElicit(sessionId, requestId, action, content);
}

function applySlashCommand(cmd: SlashOption) {
  const draft = slashMenuOrigin.value === "draft" ? inputText.value : "";
  slashMenuOrigin.value = undefined;
  if (cmd.run) {
    inputText.value = draft;
    slashDismissed.value = true;
    cmd.run();
    return;
  }
  const args = bareSlash.test(draft) ? "" : draft;
  const nextText = `${commandPrefix(cmd)}${cmd.name} ${args}`;
  if (!replaceTextareaText(textareaRef.value, nextText)) inputText.value = nextText;
  textareaRef.value?.focus();
}

// 正文里留下引用文字，文件照旧作为附件随消息发送（agy 为 resource 块，Codex 为正文前的 <file> 段，dsh 给出路径由它自己读）。
// Codex 只收 UTF-8 文本附件，图片等二进制文件只留引用文字，由它用自己的工具查看。
const binaryFile = /\.(?:png|jpe?g|gif|webp|avif|bmp|ico|icns|tiff?|pdf|zip|gz|7z|mp[34]|mov|wav|ogg|webm|woff2?|ttf|otf)$/i;
function onSelectFileMention(path: string, mention: string) {
  if (!(isCodex.value && binaryFile.test(path)) && !draftAttachments.value.some(item => item.payload.type === "file" && item.payload.path === path)) {
    draftAttachments.value.push({ label: path, payload: { type: "file", path }, mention });
  }
  fileMention.insert(mention);
}

// 模型只认这几种；`agy` 由它自己转换。
const plainImages = ["image/png", "image/jpeg", "image/webp", "image/gif"];
const imageAccept = computed(() => (isAgy.value ? "image/*" : plainImages.join(",")));
function readImageFile(file: File) {
  if (!file.type.startsWith("image/")) return;
  if (!isAgy.value && !plainImages.includes(file.type)) {
    toast.error("只支持 PNG、JPEG、WebP、GIF 图片");
    return;
  }
  if (file.size > 12 * 1024 * 1024) {
    toast.error("图片超过 12 MiB 上限");
    return;
  }
  const target = draftTarget.value;
  const reader = new FileReader();
  reader.onload = () => {
    if (unmounted || !sameDraftSession(draftTarget.value, target)) return;
    const dataUrl = typeof reader.result === "string" ? reader.result : "";
    const comma = dataUrl.indexOf(",");
    if (comma < 0) return;
    const base64 = dataUrl.slice(comma + 1);
    draftAttachments.value.push({
      label: file.name || "截图",
      payload: { type: "image", data: base64, mimeType: file.type, name: file.name || "image" },
    });
  };
  reader.readAsDataURL(file);
}

function onImageSelected(event: Event) {
  const input = event.target as HTMLInputElement;
  const file = input.files?.[0];
  if (file) readImageFile(file);
  input.value = "";
}

function readAudioFile(file: File) {
  if (!file.type.startsWith("audio/")) return;
  if (file.size > 12 * 1024 * 1024) {
    toast.error("音频超过 12 MiB 上限");
    return;
  }
  const reader = new FileReader();
  reader.onload = () => {
    const dataUrl = typeof reader.result === "string" ? reader.result : "";
    const comma = dataUrl.indexOf(",");
    if (comma < 0) return;
    const base64 = dataUrl.slice(comma + 1);
    draftAttachments.value.push({
      label: file.name || "音频",
      payload: { type: "audio", data: base64, mimeType: file.type, name: file.name || "audio" },
    });
  };
  reader.readAsDataURL(file);
}

function onAudioSelected(event: Event) {
  const input = event.target as HTMLInputElement;
  const file = input.files?.[0];
  if (file) readAudioFile(file);
  input.value = "";
}

function onPaste(event: ClipboardEvent) {
  const items = event.clipboardData?.items;
  if (!items || !status.value?.promptCapabilities?.image) return;
  for (const item of items) {
    if (item.type.startsWith("image/")) {
      const file = item.getAsFile();
      if (file) readImageFile(file);
    }
  }
}

async function onChangeConfig(configId: string, value: string) {
  if (session.value) await props.store.setConfig(session.value.sessionId, configId, value);
}

function onKeydown(event: KeyboardEvent) {
  if (event.isComposing || event.keyCode === 229) return;
  if (fileMentionRef.value?.handleKeydown(event)) return;
  const options = matchingCommands.value;
  const menuKey = options.length > 0 || (event.key === "Escape" && slashMenuOrigin.value !== undefined);
  if (menuKey && !event.shiftKey && !event.altKey && !event.ctrlKey && !event.metaKey &&
    ["ArrowDown", "ArrowUp", "Tab", "Enter", "Escape"].includes(event.key)) {
    event.preventDefault();
    event.stopPropagation();
    if (event.key === "Escape") {
      if (slashMenuOrigin.value === "empty") inputText.value = "";
      slashMenuOrigin.value = undefined;
      slashDismissed.value = true;
    } else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      const index = (activeSlashIndex.value + (event.key === "ArrowDown" ? 1 : -1) + options.length) % options.length;
      activeSlashKey.value = options[index]!.key;
      document.getElementById(`${slashListId}-${index}`)?.scrollIntoView({ block: "nearest" });
    } else applySlashCommand(options[activeSlashIndex.value]!);
    return;
  }
  if (event.key === "Escape") {
    if (collapseComposerIfIdle()) {
      event.preventDefault();
      return;
    }
  }
  if (event.key === "Enter" && event.altKey && !event.shiftKey && !event.ctrlKey && !event.metaKey) {
    event.preventDefault();
    insertTextareaText(textareaRef.value, "\n");
    return;
  }
  if (event.key === "Enter" && !event.shiftKey && !event.altKey && !event.isComposing) {
    event.preventDefault();
    void onSubmit();
  }
}

function removeDraftQuote(id: string) {
  if (props.store.loadingSession.value) return;
  draftQuotes.value = draftQuotes.value.filter(item => item.id !== id);
}

function updateDraftQuoteReply(id: string, reply: string) {
  if (props.store.loadingSession.value) return;
  const target = draftQuotes.value.find(item => item.id === id);
  if (target) target.reply = reply;
}

function addQuote(quote: HarnessQuoteItem): boolean {
  if (!isReady.value || props.store.loadingSession.value) {
    toast.warning(`当前 ${vendorLabel.value} 会话尚未就绪，请稍后再试`);
    return false;
  }
  const key = quoteDedupKey(quote);
  const incomingReply = quote.reply?.trim() || "";
  const exactExisting = draftQuotes.value.find(
    item => quoteDedupKey(item) === key && (item.reply?.trim() || "") === incomingReply,
  );
  if (exactExisting) {
    toast.info("该片段已在引用列表中");
    return true;
  }
  const emptyExisting = incomingReply
    ? draftQuotes.value.find(item => quoteDedupKey(item) === key && !item.reply?.trim())
    : undefined;
  if (emptyExisting) {
    emptyExisting.reply = incomingReply;
    toast.info("已更新该引用的回复");
    return true;
  }
  if (draftQuotes.value.length >= maxAttachedQuotes) {
    toast.info(`单次最多附带 ${maxAttachedQuotes} 条引用`);
    return false;
  }
  draftQuotes.value = [...draftQuotes.value, { ...quote, ...(incomingReply ? { reply: incomingReply } : {}) }];
  return true;
}

// 发送进行中（建会话、套用记住的模型、请求未返回）再按回车不重复提交。
let submitting = false;
async function onSubmit(typed = true) {
  if (submitting) return false;
  submitting = true;
  try {
    return await submitDraft(typed);
  } finally {
    submitting = false;
  }
}

/** 返回消息是否已发出或排上队；没发出去的留在输入框。只有主人自己敲的（`typed`）才当命令执行。 */
async function submitDraft(typed: boolean): Promise<boolean> {
  if (typed && !draftAttachments.value.length && !draftQuotes.value.length && slashMenuOrigin.value !== "empty" && !props.store.loadingSession.value) {
    const line = inputText.value.trim();
    const run = typedCommand(line);
    if (run) {
      const target = draftTarget.value;
      inputText.value = "";
      if (!await run()) returnText(target, line);
      return false;
    }
  }
  if (!canSend.value) {
    if (sendBlock.value && hasSendableDraft.value) {
      toast.warning(sendBlock.value);
      return false;
    }
    if (draftQuotes.value.length && !hasSendableDraft.value && isReady.value && !props.store.loadingSession.value) {
      toast.info("请输入针对引用内容的回复");
      textareaRef.value?.focus();
    }
    return false;
  }
  const rawText = inputText.value;
  const savedAttachments = draftAttachments.value.map(item => ({ ...item }));
  const savedQuotes = draftQuotes.value.map(item => ({ ...item }));
  const savedContinue = continueFrom.value;
  const text = formatQuotedPrompt(rawText, savedQuotes, isCodex.value && rawText.trimStart().startsWith("$"));
  const attachments = savedAttachments.map(item => item.payload);

  // 不支持回合内追加输入：回合进行中先排队，回合结束后自动发出（显示在输入浮岛上方）。
  const running = session.value;
  if (steeringQueued.value && running?.running) {
    props.store.queuePrompt(running.sessionId, {
      text,
      attachments,
      draft: { text: rawText, attachments: savedAttachments, quotes: savedQuotes },
    });
    inputText.value = "";
    draftAttachments.value = [];
    draftQuotes.value = [];
    pinToBottom();
    return true;
  }

  let targetSessionId = session.value?.sessionId ?? "";
  if (!targetSessionId) {
    const created = await props.store.createSession(props.directory);
    if (!created) return false;
    targetSessionId = created.sessionId;
    emit("sessionCreated", targetSessionId);
  }
  // 首条提示词前确认已套用本工程记住的模型与强度（建会话时没套上的补一次；主人自己选过的不覆盖）。
  if (isGroupedModels.value && props.store.isDraft(targetSessionId)) await props.store.applyRememberedChoice(targetSessionId);
  const sentTarget: AcpDraftTarget = {
    vendor: props.store.vendor,
    directory: session.value?.directory || props.directory,
    sessionId: targetSessionId,
    grokCoda: (isGrok.value || isClaude.value) && Boolean(props.store.openSessions[targetSessionId]?.router),
    fresh: props.store.isDraft(targetSessionId) && !session.value?.messages.length,
  };

  inputText.value = "";
  draftAttachments.value = [];
  draftQuotes.value = [];
  continueFrom.value = undefined;
  pinToBottom();
  const sent = await props.store.sendPrompt(targetSessionId, text, attachments, savedContinue?.file);
  if (!sent) {
    if (!unmounted && sameDraftSession(draftTarget.value, sentTarget)) {
      continueFrom.value ??= savedContinue;
      if (!inputText.value) inputText.value = rawText;
      if (!draftAttachments.value.length && savedAttachments.length) draftAttachments.value = savedAttachments;
      if (!draftQuotes.value.length && savedQuotes.length) draftQuotes.value = savedQuotes;
    } else {
      keepAcpDraftIfEmpty(sentTarget, { text: rawText, attachments: savedAttachments, quotes: savedQuotes, continueFrom: savedContinue });
    }
  }
  return sent;
}

/** 没用上的文字放回原来那个会话的输入框；等待时可能已经切到别的会话，不能盖掉那边的草稿。 */
function returnText(target: AcpDraftTarget, text: string) {
  // 第一次执行会先建会话：还停在这个新会话上就仍是原来那个输入框。
  const here = !unmounted && (sameDraftSession(draftTarget.value, target) || (!target.sessionId && draftTarget.value.directory === target.directory && draftTarget.value.fresh && Boolean(target.grokCoda) === Boolean(draftTarget.value.grokCoda)));
  if (here) inputText.value ||= text;
  else keepAcpDraftIfEmpty(target, { text, attachments: [], quotes: [] });
}

function focusInput() {
  expandComposer(true);
}

function fillPrompt(prompt: string, options?: { append?: boolean }): boolean {
  if (!isReady.value || props.store.loadingSession.value) return false;
  if (!options?.append) draftQuotes.value = [];
  inputText.value = options?.append && inputText.value.trim()
    ? `${inputText.value.trimEnd()}\n\n${prompt}`
    : prompt;
  expandComposer(true);
  return true;
}

const hasDraft = () => slashMenuOrigin.value !== "empty" && hasDraftContent.value;

/** 「发送到左侧对话」：内核收下才算发出，没收下时文字留在输入框；会话正忙、发不了或输入框里有没发的内容时不动，返回空。 */
async function send(text: string): Promise<"sent" | "filled" | ""> {
  if (busy.value || submitting || hasDraftContent.value) return "";
  inputText.value = text;
  if (!canSend.value) {
    inputText.value = "";
    return "";
  }
  return (await onSubmit(false)) ? "sent" : "filled";
}
const draftRevision = computed(() => {
  if (!hasDraft()) return;
  // 订阅文字、附件和引用的实际内容，宿主只读标记。
  void [inputText.value, draftAttachments.value.length, ...draftQuotes.value.map(item => item.reply)];
  return Symbol();
});
defineExpose({ focusInput, fillPrompt, send, addQuote, scrollToBottom: pinToBottom, hasDraft, draftRevision });
</script>

<style lang="scss" scoped>
@use "../rows/rowStyle" as *;
@use "../rows/composerStyle" as composer;

.grokModelSource {
  display: flex;
  align-items: center;
  justify-content: space-between;
  width: 100%;
  margin-top: var(--uiSpace4);
  padding: var(--uiSpace8);
  border: 0;
  border-radius: var(--uiRadiusMd);
  background: transparent;
  color: var(--uiBrandText);
  font: inherit;
  font-size: var(--uiFontBodySm);
  cursor: pointer;

  &:hover { background: var(--uiFillSubtle); }
  &:focus-visible { background: var(--uiFocusPlate); }
  &:disabled { color: var(--uiTextDisabled); cursor: default; }
}

.acpConversation {
  display: flex;
  flex-direction: column;
  flex: 1;
  min-height: 0;
  height: 100%;
  overflow: hidden;

  .acpScroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    box-sizing: border-box;
    padding: var(--uiSpace16) var(--uiSpace24);
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace16);
  }

  // 输入框上方的一行状态：连不上内核、历史被占用、会话目标；与输入浮岛同宽。
  .acpBar {
    position: relative;
    z-index: 3;
    display: flex;
    flex-shrink: 0;
    align-items: center;
    gap: var(--uiSpace8);
    box-sizing: border-box;
    width: calc(100% - 48px);
    max-width: 440px;
    min-height: 36px;
    margin: var(--uiSpace6) auto 0;
    padding: var(--uiSpace4) var(--uiSpace4) var(--uiSpace4) var(--uiSpace12);
    border-radius: var(--uiRadiusMd);
    background: var(--uiFillSubtle);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontLabel);
    line-height: var(--uiLineLabel);
    transition: max-width 220ms cubic-bezier(0.22, 1, 0.36, 1);

    &.isWide { max-width: 660px; }

    .barText {
      flex: 1;
      min-width: 0;
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .barMeta {
      flex-shrink: 0;
      color: var(--uiTextTertiary);
      font-size: var(--uiFontCaption);
      font-variant-numeric: tabular-nums;
    }

    .barIcon {
      flex-shrink: 0;
      color: var(--uiWarningIcon);
    }

    &[data-status="active"] .barIcon { color: var(--uiBrand); }

    &:is([data-status="paused"], [data-status="complete"]) .barIcon { color: var(--uiTextTertiary); }

    .barOpen {
      display: flex;
      flex: 1;
      align-items: center;
      gap: var(--uiSpace8);
      min-width: 0;
      min-height: 28px;
      padding: 0;
      border: 0;
      border-radius: var(--uiRadiusSm);
      background: transparent;
      color: inherit;
      font: inherit;
      text-align: left;
      cursor: pointer;

      strong {
        flex-shrink: 0;
        color: var(--uiTextPrimary);
        font-weight: 500;
      }

      &:hover { color: var(--uiTextPrimary); }

      &:focus-visible {
        outline: none;
        background: var(--uiFocusPlate);
      }
    }
  }

  .acpPlanToggle { gap: var(--uiSpace4); }

  .acpPermissions,
  .acpProgress {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: var(--uiSpace8);
    color: var(--uiTextSecondary);
  }

  .acpPermissions {
    > button { max-width: 100%; }

    .permissionLabel {
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;

      &.warn { color: var(--uiWarningText); }
    }
  }

  .acpSetup {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace12);
  }

  .acpAuthCard {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace12);
    width: min(100%, 360px);
    margin: 0 auto;
    text-align: center;

    .acpAuthPrimaryList {
      display: flex;
      flex-direction: column;
      gap: var(--uiSpace8);
      width: 100%;
      margin-top: var(--uiSpace4);

      .acpAuthMethodBtn {
        width: 100%;
        justify-content: center;
      }

      .acpAuthSecondaryRow {
        display: flex;
        flex-wrap: wrap;
        gap: var(--uiSpace8);
        width: 100%;

        // 按文字宽度伸展、不在按钮内折行：登录方式名称较长（如 agy 新增的 Agent Platform）时整行换行，避免文字溢出胶囊。
        .acpAuthSecondaryBtn {
          flex: 1 1 auto;
          white-space: nowrap;
          justify-content: center;
          background: var(--uiFillSubtle);

          &:hover:not(:disabled) {
            background: var(--uiFillDefault);
          }
        }
      }
    }

    .acpAuthFooter {
      display: flex;
      flex-wrap: wrap;
      justify-content: center;
      gap: var(--uiSpace12);
    }

    .acpAuthTextLink {
      padding: var(--uiSpace4);
      border: 0;
      background: transparent;
      color: var(--uiTextSecondary);
      font: inherit;
      font-size: var(--uiFontLabel);
      cursor: pointer;

      &:hover:not(:disabled) { color: var(--uiBrandText); }
      &:focus-visible { outline: none; background: var(--uiFocusPlate); }
      &:disabled { cursor: progress; }
    }
  }

  .acpCardDesc {
    margin: 0;
    font-size: var(--uiFontBodySm);
    line-height: var(--uiLineBodySm);
    color: var(--uiTextSecondary);
    overflow-wrap: anywhere;
  }

  // 进程的报错可能有多行、很长。
  .acpSetupReason {
    max-height: 200px;
    overflow-y: auto;
    white-space: pre-wrap;
  }

  .acpPathRow {
    display: flex;
    align-items: center;
    gap: var(--uiSpace8);

    > :first-child {
      min-width: 0;
      flex: 1;
    }
  }

  .acpCardActions {
    display: flex;
    flex-wrap: wrap;
    gap: var(--uiSpace8);
  }

  .acpAuthChallengeBox {
    display: flex;
    flex-direction: column;
    gap: var(--uiSpace4);
    padding: var(--uiSpace10) var(--uiSpace12);
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillSubtle);

    .acpAuthChallengeLabel {
      font-size: var(--uiFontCaption);
      color: var(--uiTextSecondary);
    }

    .acpAuthChallengeCode {
      font-family: var(--uiFontMono);
      font-size: 18px;
      font-weight: 600;
      letter-spacing: 0.12em;
      color: var(--uiTextPrimary);
      user-select: all;
    }
  }

  // 阅读列宽与内置内核的 Harness 视图一致（§11.11 min(100%, 880px)）。
  .acpMessageList {
    --rowGap: var(--uiSpace20);

    display: flex;
    flex-direction: column;
    gap: var(--rowGap);
    max-width: 880px;
    width: 100%;
    margin: 0 auto;
  }

  // 底部浮岛输入区：展开/收起、底部呼吸辉光与工具栏密度。
  .acpComposer.harnessSurface {
    @include composer.surface("acp");

    // 与旁边的按钮同样大小，但不能点。
    .acpPermissionLock {
      display: grid;
      place-items: center;

      > svg { color: var(--uiTextTertiary); }
    }

    .acpFloatingPopup {
      position: absolute;
      left: 0;
      right: 0;
      bottom: calc(100% + 8px);
      z-index: 20;
      border-radius: var(--uiRadiusMd);
      background: var(--uiBgElevated);
      box-shadow: var(--uiShadowFloat);
      padding: var(--uiSpace6);
    }

    .acpSlashPopup {
      max-height: 220px;
      overflow-y: auto;

      .acpSlashItem {
        width: 100%;
        display: flex;
        align-items: baseline;
        gap: 10px;
        padding: 6px 8px;
        border: none;
        border-radius: var(--uiRadiusSm);
        background: transparent;
        text-align: left;
        cursor: pointer;

        &.active { background: var(--uiFillSubtle); }
      }

      .acpSlashName {
        font-family: var(--uiFontMono);
        font-size: 12px;
        font-weight: 600;
        color: var(--uiBrandText);
        overflow-wrap: anywhere;
        min-width: 0;
      }

      .acpSlashSource {
        margin-left: auto;
        flex-shrink: 0;
        font-size: var(--uiFontLabel);
        color: var(--uiTextSecondary);
      }

      .acpSlashDesc {
        font-size: 12px;
        color: var(--uiTextSecondary);
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
      }
    }
  }

  .acpChipOpenBtn {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 0;
    border: 0;
    background: transparent;
    color: inherit;
    font: inherit;
    cursor: pointer;

    &:hover {
      color: var(--uiBrandText);
    }

    &:focus-visible {
      outline: none;
      background: var(--uiFocusPlate);
      border-radius: var(--uiRadiusSm);
    }
  }

  .acpSpin {
    animation: acpSpinAnim 1s linear infinite;
  }

  .acpStopNote {
    align-self: flex-start;
    padding: var(--uiSpace4) var(--uiSpace10);
    border-radius: var(--uiRadiusSm);
    background: var(--uiFillSubtle);
    color: var(--uiTextSecondary);
    font-size: var(--uiFontCaption);
    line-height: var(--uiLineCaption);

    &.warning {
      background: var(--uiWarningTint);
      color: var(--uiWarningText);
    }
  }

  .acpContextRing {
    transform: rotate(-90deg);

    .ringTrack {
      stroke: var(--uiFillStrong);
    }

    .ringFill {
      transition: stroke-dashoffset var(--uiDurationBase) var(--uiEaseStandard);
    }
  }
}

:global(.acpUsagePopover) {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace8);
  padding: var(--uiSpace4);
  font-size: var(--uiFontLabel);
  color: var(--uiTextPrimary);
}

:global(.acpUsagePopover .acpUsageHead) {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace8);
  font-weight: 500;
}

:global(.acpUsagePopover .acpUsagePct) {
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
}

:global(.acpUsagePopover .acpUsageRow) {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--uiSpace8);
  color: var(--uiTextSecondary);
  font-size: var(--uiFontCaption);
}

:global(.acpUsagePopover .acpUsageTrack) {
  height: 4px;
  overflow: hidden;
  border-radius: var(--uiRadiusFull);
  background: var(--uiFillDefault);
}

:global(.acpUsagePopover .acpUsageBar) {
  height: 100%;
  border-radius: var(--uiRadiusFull);
  transition: width var(--uiDurationBase) var(--uiEaseStandard);
}

@include composer.optionMenu("acp");

:global(.acpPathDialogBody) {
  display: flex;
  flex-direction: column;
  gap: var(--uiSpace10);
}

:global(.acpPathDialogBody .acpPathCurrent) {
  display: flex;
  flex-direction: column;
  gap: 4px;
}

:global(.acpPathDialogBody .acpPathLabel) {
  font-size: var(--uiFontCaption);
  color: var(--uiTextTertiary);
}

:global(.acpPathDialogBody .acpPathVal) {
  font-family: var(--uiFontMono);
  font-size: var(--uiFontCaption);
  color: var(--uiTextPrimary);
  word-break: break-all;
}

@keyframes acpSpinAnim {
  from { transform: rotate(0deg); }
  to { transform: rotate(360deg); }
}

@media (prefers-reduced-motion: reduce) {
  .acpConversation .acpComposer.harnessSurface {
    @include composer.surfaceStill;
  }

  .acpConversation .acpBar { transition: none; }
}
</style>
