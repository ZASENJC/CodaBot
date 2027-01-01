// Coda 会话能力：DeepSeek Harness（dsh）插件的第二部分，由 codaModelRouter.mjs 挂载。
//
// dsh 的 ACP 只有对话、选模型和授权；命令、计划、目标、提问、后台任务、子代理、运行中追加、改名与分叉在协议里都没有入口，
// 发生了什么也不上报。本模块在 dsh 进程内补上这一层接口：
//   - 返回的 methods 由入口模块按 Coda 下发的 `call` 调用，结果以 `reply` 上报；
//   - 会话里发生的事以 `session { sessionId, type, data }` 上报，`sessionId` 一律是最上层会话。
//
// 约束与入口模块相同：零依赖、不读写磁盘；挂载必须同步；监听器绝不抛错。文案与取舍都由 Coda 决定，这里只转述。

// 主人在 Coda 里有别的入口（权限），或会把会话内容发给开发商（反馈）：不列出，也不执行。
const hiddenCommands = new Set(['permission', 'feedback'])
// 命令超过这个时间还没做完（压缩要调模型）就先答「进行中」，做完后另行上报。
const commandReplyMs = 2000
const maxQuoteChars = 8000
const maxDiffChars = 600 * 1024
const maxListed = 200
// 主人自己登录的 DeepSeek 路由有随账号附带的搜索，仍用它。
const ownSearch = new Map([['deepseek-official', 'deepseek-official'], ['deepseek-account', 'deepseek-official']])

const clip = (value, limit = maxQuoteChars) => {
  const text = typeof value === 'string' ? value : ''
  return text.length > limit ? `${text.slice(0, limit)}…` : text
}

const textOf = (content) =>
  typeof content === 'string'
    ? content
    : (Array.isArray(content) ? content : []).filter((block) => block?.type === 'text').map((block) => block.text).join('\n')

const parseArgs = (raw) => {
  try {
    const args = typeof raw === 'string' ? JSON.parse(raw) : raw
    return args && typeof args === 'object' ? args : {}
  } catch {
    return {}
  }
}

const freeze = (value) => {
  if (value && typeof value === 'object') {
    for (const item of Object.values(value)) freeze(item)
    Object.freeze(value)
  }
  return value
}

const eventsOf = (session) => session.snapshotEvents?.() ?? session.events ?? []
const idOf = (session) => String(session.header.id)
const isChild = (session) => session.header.origin === 'subagent'

/**
 * 挂载会话能力。`host` 由入口模块提供：
 * `signal` 插件卸载时中止；`service(key)` 取 dsh 服务（没有时为 undefined）；`report(kind, data)` 上报；
 * `rootOf(sessionId)` 子代理对应的最上层会话；`request(path, body, signal)` 向模型桥发请求并取回 JSON。
 */
export function mountSession(ctx, { signal, service, report, rootOf, request, randomId, messageOf }) {
  const tell = (sessionId, type, data = {}) => report('session', { sessionId, type, data })
  const quietly = (run) => (...args) => {
    try {
      return run(...args)
    } catch {
      // 监听失败不影响 dsh
    }
  }

  const rootAgent = (sessionId) => {
    const agent = service('agents')?.get(sessionId)
    if (!agent) throw new Error('会话还没有在 dsh 里打开')
    return agent
  }
  const need = (key, label) => {
    const found = service(key)
    if (!found) throw new Error(`当前 dsh 没有${label}功能`)
    return found
  }

  // ---------- 停止 ----------
  // 主人按下停止后，子代理收尾、后台任务结束都会给会话投一条消息把它叫醒。停止期间这些消息只留在收件箱里，
  // 主人下次发言时一起交给模型。
  const halted = new Set()
  const resume = (id) => halted.delete(id)

  const descendants = async (id) => {
    const listed = await Promise.resolve(service('subagents')?.listDescendants?.(id, signal)).catch(() => undefined)
    return (listed ?? []).filter((item) => item.kind === 'child')
  }

  const pauseGoal = (agent) => {
    const goals = service('goals')
    const goal = goals?.get(agent)
    // 暂停会顺带中止正在跑的这一轮；没有在自动推进的目标不动。
    if (goal?.phase === 'active' && goal.activation === 'armed') goals.pause(agent, { id: goal.id, revision: goal.revision })
  }

  const liveJobs = (id) =>
    (service('jobs')?.list(id) ?? []).filter((job) => job.owner === id && (job.status === 'running' || job.status === 'stopping'))

  /** 后台任务可能是子代理起的，`dsh` 只认起它的那个会话。 */
  const ownerOf = async (id, jobId) => {
    const jobs = need('jobs', '后台任务')
    const owners = [id, ...(await descendants(id)).map((child) => String(child.id))]
    return owners.find((owner) => jobs.list(owner).some((job) => job.owner === owner && String(job.id) === String(jobId))) ?? id
  }

  // ---------- 各项状态 ----------
  const goalOf = (agent) => {
    const goal = service('goals')?.get(agent)
    return goal
      ? {
          objective: clip(goal.objective),
          phase: goal.phase,
          armed: goal.activation === 'armed',
          rounds: goal.roundsStarted,
          maxRounds: goal.maxGoalRounds,
          reason: goal.blockedReason?.code,
          message: goal.blockedReason?.message === undefined ? undefined : clip(goal.blockedReason.message, 500),
        }
      : null
  }

  const jobCalls = new Map() // 后台任务编号 -> 启动它的工具调用
  const jobView = (job, status = job.status) => ({
    id: String(job.id ?? job.jobId),
    kind: job.kind,
    label: clip(job.label, 500),
    status,
    callId: jobCalls.get(String(job.id ?? job.jobId)),
    startedAt: job.startedAt,
    finishedAt: job.finishedAt,
    detail: job.detail === undefined ? undefined : clip(job.detail, 500),
    progress: job.progress === undefined ? undefined : clip(job.progress, 200),
  })

  const projection = (session, key) => {
    try {
      return service('sessionProjections')?.snapshot(session, [key])?.values?.[key]
    } catch {
      return undefined
    }
  }

  async function listCommands(agent) {
    const commands = (service('commands')?.list(agent) ?? [])
      .filter((command) => !hiddenCommands.has(command.name))
      .map(({ name, description, input }) => ({ name, description, hint: input?.hint }))
    const skills = await Promise.resolve(service('skills')?.list({ cwd: agent.session.header.cwd, scope: agent })).catch(() => [])
    return {
      commands,
      skills: (skills ?? [])
        .filter((skill) => skill.invocation?.userInvocable !== false)
        .slice(0, maxListed)
        .map(({ name, description, source, path }) => ({ name, description: clip(description, 500), source: String(source ?? ''), path })),
    }
  }

  const asks = new Map() // 提问编号 -> 交回答案
  const commandAborts = new Map() // 会话 -> 正在执行的命令

  // ---------- Coda 下发的方法 ----------
  const methods = {
    /** 会话打开后取一次现状。 */
    async open(id) {
      const agent = rootAgent(id)
      const session = agent.session
      const [listed, children] = await Promise.all([listCommands(agent), descendants(id)])
      return {
        ...listed,
        running: agent.status === 'running',
        title: service('sessionTitle')?.get(session)?.title,
        plan: service('planMode')?.get(agent)?.active === true,
        goal: goalOf(agent),
        todos: projection(session, 'todos') ?? [],
        context: projection(session, 'contextPressure'),
        jobs: liveJobs(id).map((job) => jobView(job)),
        agents: children.slice(-maxListed).map((child) => ({
          id: String(child.id),
          parentId: child.parentId === undefined || String(child.parentId) === id ? undefined : String(child.parentId),
          name: child.name,
          label: child.label,
          running: service('agents')?.get(child.id)?.status === 'running',
        })),
      }
    },
    commands: (id) => listCommands(rootAgent(id)),
    async command(id, { line }) {
      const text = String(line ?? '').trim()
      const name = /^\/(\S+)/.exec(text)?.[1]
      if (!name || hiddenCommands.has(name)) throw new Error('这里不能执行这个命令')
      const agent = rootAgent(id)
      if (commandAborts.has(id)) throw new Error('上一个命令还没做完')
      resume(id)
      const abort = new AbortController()
      commandAborts.set(id, abort)
      const work = Promise.resolve(need('commands', '命令').execute(agent, text, [], AbortSignal.any([signal, abort.signal])))
        .then((done) => {
          if (!done) throw new Error(`dsh 没有 /${name} 这个命令`)
          return { kind: done.result?.kind, text: clip(done.result?.text) }
        })
        .catch((error) => ({ kind: 'error', text: messageOf(error) }))
        .then((result) => ({ ...result, stopped: abort.signal.aborted }))
        .finally(() => commandAborts.delete(id))
      const slow = Symbol('slow')
      const first = await Promise.race([work, new Promise((resolve) => setTimeout(resolve, commandReplyMs, slow))])
      if (first !== slow) return first
      work.then((result) => tell(id, 'command', { name, ...result }))
      return { pending: true }
    },
    /** 运行中追加，或在空闲时开始一轮；图片先存进 dsh 的附件库。 */
    async send(id, { text, images }) {
      const agent = rootAgent(id)
      const content = []
      if (Array.isArray(images) && images.length > 0) {
        const route = agent.model?.current?.() ?? agent.options
        const info = await service('llm')?.resolveModelInfo?.(route.provider, route.model, signal)
        if (info?.inputModalities && !info.inputModalities.includes('image')) throw new Error('当前模型不能看图片')
        const saved = await need('attachments', '附件').saveImages(
          images.map(({ data, mimeType }) => ({ data: Buffer.from(String(data), 'base64'), mediaType: mimeType })),
          signal,
        )
        content.push(...saved.map((ref) => ({ type: 'image', attachment: ref })))
      }
      if (typeof text === 'string' && text !== '') content.push({ type: 'text', text })
      if (content.length === 0) throw new Error('消息是空的')
      agent.steer(freeze({ role: 'user', content, source: { kind: 'user' }, id: randomId() }))
      return true
    },
    /**
     * 停下子代理、暂停目标，此后不让别的事叫醒会话；`jobs` 为真时连后台任务一起停。
     * 会话自己的回合由 Coda 随后用 ACP 的 `session/cancel` 取消，这样 ACP 才会报「已取消」。
     */
    async stop(id, { jobs }) {
      const agent = rootAgent(id)
      halted.add(id)
      commandAborts.get(id)?.abort(new Error('已停止'))
      pauseGoal(agent)
      const children = await descendants(id)
      for (const child of children) service('subagents')?.interrupt?.(child.id, { kind: 'user' })
      if (jobs) {
        for (const owner of [id, ...children.map((child) => String(child.id))]) {
          for (const job of liveJobs(owner)) service('jobs').kill(job.id, owner, 'stopped by the user')
        }
      }
      return true
    },
    /** 停下一个子代理和它分派出去的子代理，它们的后台任务一起停；会话自己接着做。 */
    async stopAgent(id, { agentId }) {
      if (!(await descendants(id)).some((child) => String(child.id) === agentId)) throw new Error('没有找到这个子代理')
      for (const owner of [agentId, ...(await descendants(agentId)).map((child) => String(child.id))]) {
        need('subagents', '子代理').interrupt(owner, { kind: 'user' })
        for (const job of liveJobs(owner)) service('jobs').kill(job.id, owner, 'stopped by the user')
      }
      return true
    },
    plan: (id, { active }) => need('planMode', '计划模式').set(rootAgent(id), active === true),
    goal(id, { action, objective, maxRounds }) {
      const agent = rootAgent(id)
      const goals = need('goals', '目标')
      const current = goals.get(agent)
      const ref = current && { id: current.id, revision: current.revision }
      const open = current && current.phase !== 'complete'
      const limit = maxRounds || current?.maxGoalRounds
      const again = action === 'resume' || (action === 'set' && open && current.objective === objective)
      if (again && current && current.roundsStarted >= limit) throw new Error(`已经跑了 ${current.roundsStarted} 轮，要接着跑先把轮数上限调大`)
      if (action === 'set' || action === 'resume') resume(id)
      if (action === 'set' && again) {
        // 目标没变就只改上限，轮数接着算；换了目标从头开始。
        const edited = goals.edit(agent, ref, { maxGoalRounds: limit })
        if (edited.phase !== 'active' || edited.activation !== 'armed') goals.resume(agent, { id: edited.id, revision: edited.revision })
      } else if (action === 'set') {
        if (open) goals.clear(agent, ref)
        goals.create(agent, { objective, ...(maxRounds ? { maxGoalRounds: maxRounds } : {}) })
      } else if (action === 'pause' || action === 'resume' || action === 'clear') {
        if (!ref) throw new Error('这个会话没有目标')
        goals[action](agent, ref)
      } else if (action !== 'get') throw new Error('不认识的目标操作')
      return goalOf(agent)
    },
    rename: (id, { title }) => need('sessionTitle', '改名').rename(rootAgent(id).session, String(title)).title,
    jobs(id) {
      const jobs = service('jobs')
      return (jobs?.list(id) ?? []).filter((job) => job.owner === id).slice(-maxListed).map((job) => jobView(job))
    },
    async jobOutput(id, { jobId }) {
      const read = need('jobs', '后台任务').readAt(jobId, 0, await ownerOf(id, jobId))
      return { text: (read.chunks ?? []).map((chunk) => chunk.text ?? '').join(''), lossy: read.lossy === true }
    },
    stopJob: async (id, { jobId }) => need('jobs', '后台任务').kill(jobId, await ownerOf(id, jobId), 'stopped by the user'),
    /** 主人的每次发言，以及到下一次发言前最后一个回合的结尾：从那里分叉就带上这次发言的全部回答。 */
    turns(id) {
      const turns = []
      for (const event of eventsOf(rootAgent(id).session)) {
        if (event.type === 'user/message' && event.data?.source?.kind === 'user') {
          const text = clip(textOf(event.data.content), 500)
          // 同一轮里追加的话并进这一轮。
          if (turns.length > 0 && turns.at(-1).at === undefined) turns.at(-1).text += `\n${text}`
          else turns.push({ text, time: event.time, at: undefined })
        } else if (event.type === 'turn/end' && turns.length > 0) turns.at(-1).at = event.seq
      }
      return turns.filter((turn) => turn.at !== undefined).slice(-maxListed)
    },
    async fork(id, { at }) {
      const parent = rootAgent(id)
      const events = eventsOf(parent.session)
      const ends = events.filter((event) => event.type === 'turn/end')
      const cut = at ?? ends.at(-1)?.seq
      const end = ends.find((event) => event.seq === cut)
      if (!end) throw new Error('只能从已经结束的一轮分叉')
      const sessionId = globalThis.crypto.randomUUID()
      const route = parent.model?.current?.() ?? parent.options
      const agentOptions = { provider: route.provider, model: route.model }
      const agents = need('agents', '会话')
      const source = parent.session.readonlyView?.()
      let handle
      if (source?.fork && agents.createFromData) {
        // 由内核校验落盘边界、继承目录并写入分叉标记。0.3 要求 mode，0.4 只接受新建语义。
        const child = await source.fork(sessionId, { at: cut, signal })
        handle = await agents.createFromData(child, { mode: 'create', agentOptions, signal })
      } else {
        // 0.2 没有会话数据接口，仍由创建入口接收历史。
        handle = await agents.create({
          sessionId,
          seed: [
            ...events.filter((event) => event.seq <= cut),
            { type: 'session/end-seed', seq: cut + 1, time: end.time, data: { inherited: true } },
          ],
          inheritedEventCount: cut + 1,
          meta: { cwd: parent.session.header.cwd, isSeeded: true },
          agentOptions,
        })
      }
      // 只为写下日志：随后由 Coda 按普通会话续接。
      await handle.dispose()
      return { sessionId }
    },
    /** 工程换了文件夹：dsh 不肯换目录续接，从没打开的原会话在新目录派生一份，内容、标题都在，原会话不动。 */
    async carry(id, { cwd }) {
      const sessionId = globalThis.crypto.randomUUID()
      const data = service('sessionData')
      if (data?.open) {
        const source = await data.open(id, { mode: 'read', signal })
        if (source.isEmpty) throw new Error('这个会话还没有内容')
        // 新会话的日志在创建时已整份写下。
        const child = await source.fork(sessionId, { at: source.seq - 1, meta: { cwd } })
        await child.flush().finally(() => child.close())
        return { sessionId }
      }
      // 0.2 没有会话数据接口：读出日志，停在最后一个结束的回合，从创建入口写下。
      const handle = await need('sessionPersistence', '会话存储').open(id, 'read', { signal })
      const events = await handle.read(undefined, undefined, { signal }).then((read) => read.events).finally(() => handle.close())
      const end = events.findLast((event) => event.type === 'turn/end')
      if (!end) throw new Error('这个会话还没有完整的一轮')
      const { provider, model } = need('agentDefaultModel', '默认模型').currentSelection()
      const made = await need('agents', '会话').create({
        sessionId,
        seed: [
          ...events.filter((event) => event.seq <= end.seq),
          { type: 'session/end-seed', seq: end.seq + 1, time: end.time, data: { inherited: true } },
        ],
        inheritedEventCount: end.seq + 1,
        meta: { cwd, isSeeded: true },
        agentOptions: { provider, model },
      })
      await made.dispose()
      return { sessionId }
    },
    answer(_id, { askId, answers }) {
      const settle = asks.get(askId)
      if (!settle) throw new Error('这个问题已经结束')
      settle(Array.isArray(answers) ? answers : undefined)
      return true
    },
  }

  // ---------- 转述会话里发生的事 ----------
  const busy = new Set() // 已报「运行中」的会话
  const ends = new Map() // 会话 -> 最近一轮怎么结束的
  const spawns = new Map() // 会话 -> 还没对上子代理的调用
  const background = new Set() // 工具已经返回、任务还在跑的后台任务

  const causeOf = (agent) => {
    const waiting = [...(agent.inbox?.nextStep ?? []), ...(agent.inbox?.nextTurn ?? [])]
    if (waiting.length === 0 || waiting.some((message) => message.source?.kind === 'user')) return undefined
    const { kind, summary, round, stopReason, senderSessionId } = waiting[0].source ?? {}
    return { kind, summary: summary === undefined ? undefined : clip(summary, 500), round, stopReason, agent: senderSessionId }
  }

  const endOf = (reason) => ({
    kind: reason?.kind,
    error: reason?.kind === 'error' ? { message: clip(reason.error?.message), code: reason.error?.code } : undefined,
  })

  // 文件工具在结果里带着改动前后的内容；太大就不转，前端按参数显示。
  const diffsOf = (meta) => {
    const diffs = Array.isArray(meta?.diffs) ? meta.diffs : []
    const kept = diffs
      .filter((diff) => typeof diff?.path === 'string' && typeof diff.newText === 'string')
      .map(({ path, oldText, newText }) => ({ path, oldText: typeof oldText === 'string' ? oldText : null, newText }))
    const size = kept.reduce((sum, diff) => sum + diff.newText.length + (diff.oldText?.length ?? 0), 0)
    return size <= maxDiffChars ? kept : []
  }

  function onRootEvent(id, event) {
    const { type, data } = event
    if (type === 'turn/end') ends.set(id, endOf(data.reason))
    else if (type === 'session/title') tell(id, 'title', { title: clip(data.title, 200) })
    else if (type === 'todo/write') tell(id, 'todos', { todos: data.todos })
    else if (type === 'plan/mode') tell(id, 'plan', { active: data.active === true })
    else if (type === 'compaction/start') tell(id, 'compaction', { id: data.compactionId, running: true })
    else if (type === 'compaction/end') {
      tell(id, 'compaction', { id: data.compactionId, running: false, error: data.error === undefined ? undefined : clip(data.error?.message ?? String(data.error), 500) })
    } else if (type === 'llm/retry') {
      tell(id, 'retry', { attempt: data.retry, max: data.maxRetries, message: clip(data.failure?.message, 500), code: data.failure?.code })
    } else if (type === 'assistant/message' && data.usage) tell(id, 'usage', data.usage)
    else if (type === 'tool/result') {
      const diffs = diffsOf(data.meta)
      if (diffs.length > 0) tell(id, 'diffs', { callId: String(data.message?.toolCallId ?? ''), diffs })
    }
  }

  function onChildEvent(root, id, event) {
    const { type, data } = event
    const say = (fields) => tell(root, 'agent', { id, at: event.time, ...fields })
    if (type === 'subagent/descriptor') say({ label: data.label })
    else if (type === 'turn/start') say({ running: true })
    else if (type === 'tool/call') say({ tool: { name: data.name, arguments: clip(data.arguments) } })
    else if (type === 'assistant/message') {
      const text = textOf(data.message?.content)
      say({ text: text === '' ? undefined : clip(text), usage: data.usage })
    } else if (type === 'turn/end') say({ running: false, end: endOf(data.reason) })
    else if (type === 'approval/asked') refusals.set(data.id, { tool: data.toolName, reason: clip(data.reason, 1000) })
    else if (type === 'approval/decided') {
      const asked = refusals.get(data.id)
      refusals.delete(data.id)
      if (asked && data.outcome !== 'allowed-once') say({ refused: asked })
    }
  }
  const refusals = new Map() // 子代理的授权申请：它没有自己的授权通道，dsh 直接拒绝

  // 根会话和子代理都可能再派子代理、起后台任务。
  function onAnyEvent(root, id, event) {
    const { type, data } = event
    if (type === 'tool/call' && /^subagent/.test(data.name)) {
      const waiting = spawns.get(id) ?? []
      waiting.push({ callId: String(data.callId), label: parseArgs(data.arguments).description })
      spawns.set(id, waiting)
    } else if (type === 'subagent/catalog') {
      const waiting = spawns.get(id) ?? []
      const at = waiting.findIndex((call) => call.label === data.label)
      const [call] = at < 0 ? [] : waiting.splice(at, 1)
      tell(root, 'agent', {
        id: String(data.childId),
        at: event.time,
        startedAt: data.childCreatedAt,
        parentId: id === root ? undefined : id,
        callId: id === root ? call?.callId : undefined,
        name: data.name,
        label: data.label,
      })
    } else if (type === 'job/registered') {
      if (data.toolCall?.callId) jobCalls.set(String(data.jobId), String(data.toolCall.callId))
    } else if (type === 'tool/result') {
      const callId = String(data.message?.toolCallId ?? '')
      const waiting = spawns.get(id)
      if (waiting) spawns.set(id, waiting.filter((call) => call.callId !== callId))
      // 工具已经返回、任务还在跑：这才是后台任务，前台命令不算。
      for (const job of liveJobs(id)) {
        if (jobCalls.get(String(job.id)) !== callId || background.has(String(job.id))) continue
        background.add(String(job.id))
        tell(root, 'job', jobView(job))
      }
    } else if (type === 'job/settled') {
      if (background.delete(String(data.jobId))) tell(root, 'job', jobView(data))
      jobCalls.delete(String(data.jobId))
    }
  }

  ctx.on('session/event', quietly((session, event) => {
    const id = idOf(session)
    const root = rootOf(id)
    if (isChild(session)) onChildEvent(root, id, event)
    else onRootEvent(id, event)
    onAnyEvent(root, id, event)
  }))

  const goalSoon = (agent) => {
    if (agent?.session) tell(idOf(agent.session), 'goal', { goal: goalOf(agent) })
  }
  ctx.on('goal/changed', quietly(({ agent }) => goalSoon(agent)))
  ctx.on('goal/activation-changed', quietly((payload) => goalSoon(service('agents')?.get(payload.sessionId ?? payload.agent?.id))))

  ctx.on('agent/inbox/inserted', quietly(({ agent, message }) => {
    if (!isChild(agent.session) && message.source?.kind === 'user') resume(idOf(agent.session))
  }))

  // 停止时还没轮到的消息会被内核丢掉。
  ctx.on('agent/inbox/discarded', quietly(({ agent, message }) => {
    if (!isChild(agent.session) && message.source?.kind === 'user') tell(idOf(agent.session), 'unsent', { text: textOf(message.content) })
  }))

  ctx.on('agent/status', quietly(({ agent, status }) => {
    if (isChild(agent.session)) return
    const id = idOf(agent.session)
    if (status === 'running') {
      if (halted.has(id)) return
      busy.add(id)
      ends.delete(id)
      tell(id, 'status', { running: true, cause: causeOf(agent) })
    } else if (busy.delete(id)) tell(id, 'status', { running: false, end: ends.get(id) })
  }))

  ctx.on('session/disposed', quietly((session) => {
    const id = idOf(session)
    for (const set of [halted, busy]) set.delete(id)
    for (const map of [ends, spawns]) map.delete(id)
  }))

  // 停止之后被别的事叫醒：把消息放回收件箱，这一轮不开始。
  ctx.on('agent/pre-step', async ({ agent, messages }, next) => {
    const id = idOf(agent.session)
    if (messages.length === 0 || !halted.has(rootOf(id))) return next()
    const waiting = new Set([...agent.inbox.nextStep, ...agent.inbox.nextTurn].map((message) => message.id))
    for (const message of [...messages].reverse()) if (!waiting.has(message.id)) agent.inbox.prepend('next-step', message)
    return { kind: 'reject' }
  }, { prepend: true })

  // 授权卡上写明理由：dsh 的 ACP 只带工具名和参数。
  ctx.on('approval/request', (request, next) => {
    try {
      const session = request?.agent?.session
      const shown = request?.displayReason
      const reason = shown?.zh ?? shown?.['zh-CN'] ?? request?.reason ?? shown?.en
      if (session && !isChild(session) && request.callId !== undefined && reason) {
        tell(idOf(session), 'approval', { callId: String(request.callId), reason: clip(reason, 2000) })
      }
    } catch {
      // 少一句理由不影响授权
    }
    return next()
  }, { prepend: true })

  // 提问与计划确认：交给 Coda 出卡，等主人作答；这一轮被停止时撤回。
  ctx.on('user-questions/request', async (request_, next) => {
    const session = request_?.agent?.session
    if (!session || isChild(session)) return next()
    const abort = request_.signal
    if (abort?.aborted) throw abort.reason
    const askId = randomId()
    const sessionId = idOf(session)
    return new Promise((resolve, reject) => {
      const close = () => {
        asks.delete(askId)
        abort?.removeEventListener('abort', onAbort)
      }
      const onAbort = () => {
        close()
        tell(sessionId, 'askClosed', { askId })
        reject(abort.reason)
      }
      asks.set(askId, (answers) => {
        close()
        if (answers) return resolve({ answers })
        const dismissed = new Error('the user dismissed the question')
        dismissed.name = 'UserQuestionError'
        dismissed.code = 'ASK_CANCELLED'
        reject(dismissed)
      })
      abort?.addEventListener('abort', onAbort, { once: true })
      tell(sessionId, 'ask', { askId, callId: request_.callId, questions: request_.questions })
    })
  }, { prepend: true })

  // ---------- 联网搜索 ----------
  // 用主人在 Coda 里选的搜索服务。旧版 dsh 没有注册入口时不提供。
  ctx.inject(['web'], (scope) => {
    try {
      const web = scope.web
      if (typeof web.registerSearchProvider !== 'function') return
      const own = (route) => (ownSearch.has(route) ? web.searchProviders?.get?.(ownSearch.get(route)) : undefined)
      web.registerSearchProvider({
        id: 'coda',
        title: 'Coda',
        available: () => true,
        ready: async (route) => {
          const provider = own(route)
          return provider ? ((await provider.ready?.(route)) ?? true) : true
        },
        async search(query, abort) {
          const provider = own(query.llmProvider)
          if (provider) return provider.search(query, abort)
          return request('/dsh/v1/search', { query: query.query, maxResults: query.maxResults }, abort)
        },
      })
    } catch {
      // 没有搜索不影响其他功能
    }
  })

  return methods
}
