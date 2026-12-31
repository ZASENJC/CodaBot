# iCloud 同步与直连合并

[本机生活路由](../../routes/life.rs)在 `strictLocalWith` 和 `agentOperation` 守卫后调用[同步入口](../cloud.rs)的 `run`，处理 `cloudStatus`、`cloudPreview`、`cloudSave`、`cloudSync` 和 `cloudResolve`。同步范围见 [iCloud 同步设计](../../../../../docs/lifeAssistantDesign.md#icloud-同步)。

桌面 Bot 经 `Control::watchLife` 启动 `watch`，[手机宿主](../../mobile/mod.rs)在恢复清理进度后启动，只有前台接收任务。每轮先读已有授权，再按会话和设备核对身份。关闭后停止周期拉取，重新启用须预览并确认。[本机清理](../../mobile/clear.rs)预览时中断在途同步，确认期间暂停自动同步。每轮同步持有宿主停服准入和手机历史读锁，等待唤醒时释放。退到后台、[退出登录或重新登录](../../routes/account.rs)使旧任务失效，宿主停服经 `closeAdmission` 取消并排空。

- [渠道](./channel.rs)按登录快照核对账户，不向 Coda 的服务器发送生活数据。开启 CloudKit 构建后，iOS 先向已绑定的 Mac 发起[签名查询](../../routes/harnessRelay/mod.rs)，Mac 在已有批准有效时保存设备登记摘要。Mac 逐台核对摘要、当前账户批准清单和客户端登记。两端另查原生账户可用性。
- [存储](./storage.rs)复用生活库事务和原件回收。业务写入、偏好清理和生活库清理按[接线说明](../cloudData/readme.md#事务与接线)调用。首次启用与扩大范围须在五分钟内确认预览，保存时重新核对账户、范围和双方修订。
- 网络等待期间释放数据库和文件锁。授权变化通知在途请求取消。[Apple 桥](../apple.rs)在建区和保存前复核登录和授权，释放会话时取消原生操作。写回时核对授权代次，在本机事务提交前立即尝试取得账户快照锁，冲突则回滚。
- [合并](./merge.rs)按类别调用 `cloudData::list` 获取含墓碑的索引，按需调用 `read` 和 `apply`。业务层提供稳定的哈希标识、修订、解码字节数及本机预览详情，并负责按已选范围投影、核验和保留附件关联。每轮从头分页，以原始页末标识校验游标，按授权过滤后再统计和读取正文。双方同时变更时保存冲突副本并暂停该项，内容一致后按账户、类别和标识更新基线。原件跟随已确认的关联，关联冲突期间保留两端各自的文件。

同步状态按渠道各占一行。iCloud 一行，直连的每台设备一行，记录范围、基线归属和上次对齐的位置。变更序号由各渠道共用，每次业务写入递增，并给来源以外的直连设备记下新变更。基线与冲突按归属区分，规则暂停也按归属登记，任一渠道仍有冲突时规则保持暂停。

生活库升到第 11 版时，[存储](./storage.rs)的 `retire` 停用已移除渠道的授权并恢复被它暂停的规则。单看归属摘要分不清已关闭的渠道，此时保留冲突记录，重新启用 iCloud 后按记录再次暂停。

自动同步期间，[存储](./storage.rs)更新生活修订时发送失效信号。每轮结束后，[手机宿主](../../mobile/mod.rs)至多通知前台界面一次。即使后续类别中断，界面仍可读到已提交的变更。桌面沿用提醒查询返回的生活修订刷新。

## 设备直连

[直连入口](./direct.rs)复用渠道、合并器和冲突表，账单、备忘与原件由[记录交换](../sync.rs)传送。手机持有一条只在合并期间有效的调用通道，[协调端](../../continuity/lifeMerge.rs)把每次动作经[加密通道](../../../../../docs/botContinuity.md#生活数据的端到端加密)送到电脑，由电脑的 `serve` 应答。动作与 iCloud 相同，为 `list`、`read`、`metadata` 和带 `expected` 的 `put`，另有 `hold` 送达待选择的冲突清单，电脑据此暂停同一批规则。

- 每台设备的状态行记两端的对齐进度。`changed` 是对端可能还不知道的最近一次变更序号，`synced` 是取索引时的本端序号，`mark` 是同一次对齐时对端的序号。`Probe` 只交换进度，两端都没有新变化且记得同一次对齐时结束。一端的库被清空或还原后序号不再相符，会重新核对索引。`Finish` 在一轮交换完成后登记进度，期间的新变化序号更大，继续算作待同步。
- 生活库提交后调用 `announce`，订阅方自行查库判断。电脑的观看流据此向正在连接的手机插入一帧提醒，本人点「立即同步」时经 `nudge` 提醒，手机仍在传时继续等待。提醒帧不带内容，手机随后经加密通道来取。
- 缺少原件的记录先跳过并提示数量。原件恢复不改变序号，本人点「立即同步」时重新核对索引。
- 首次合并时，修订相同的十六进制摘要直接登记基线，不逐项取回正文。
- 先合并钱包配置，再合并引用分类的固定偏好和别名。历史规则等子钱包就位后接收，固定偏好和别名等所引用的分类两端一致后接收。未到位时电脑对 `put` 答复 `waiting`，手机跳过下载，两者都不登记基线，对齐后再取。
- 整类重读后仍写不进的一项记下错误，其余内容照常合并，待选择的冲突清单也照常送达。
- 子钱包等待选择期间，不执行它名下历史规则和单笔归属的删除。钱包配置没有合并完时，本轮不处理单笔归属。子钱包或账单在一端恢复时，随它消失的内容不再算作删除，由另一端补回。
- 两端都改过的别名取并集。固定偏好只差所引用分类的名称时，等分类对齐，不另外询问。
- 写入可能在接收端引出规则历史、账户等变化。此时把变更也记给来源设备，由它再取一次。
- 冲突在手机上选择。两侧副本都在本机，`settle` 在一个事务内生效。保留本机时以对端版本作基线，下次合并把本机版本写过去。
- 清空本机偏好后，固定偏好从该设备的直连范围中移除，这一类的冲突一并放弃，重新开启直连后恢复。`Finish` 带上双方是否仍在同步固定偏好，两端据此提示。停止直连时恢复被暂停的规则并丢弃基线。清理中断时，下次打开设备列表会补做。

## 本人处理冲突

[桌面](../../../../../apps/desktop/ui/src/components/life/lifeCloud.vue)和 [iOS](../../../../../apps/ios/app/lifeCloud.swift)经[共享契约](../../../../../packages/contracts/src/clientPolicy.ts)调用[冲突处理](./conflicts.rs)。普通状态只给冲突数。查看时调用 `cloudStatus`，传从零开始的 `offset`，读取 `cloudStatus.conflictPage`。每页至多 12 项，按当前账户和已开启类别筛选。iCloud 的摘要只显示短标识、版本、删除状态、字节数及可识别的固定类别或开关状态，附件摘要只查元数据。命令带 `peer` 时查询或处理直连冲突，由[业务映射](../cloudData/outline.rs)给出名称和要点。

本人逐项选择并确认后，`cloudResolve` 携带 `requestId`、页内返回的 `offset`、该项 `token` 作为 `cloudToken`，以及 `cloudChoice`。选 `local` 时以远端原修订为 `expected` 条件上传，核对回执后再确认本机基线。选 `remote` 时在同一写事务应用已核实的远端内容并复读本机投影。任一侧版本变化时重新同步并核对，旧选择失效。上传已送达而本机确认中断时，下一轮按实际内容重新合并。

## 业务映射接口

[业务映射](../cloudData.rs)在调用者的 SQLite 事务内读写。`cloud::Item` 的 `id` 为协议哈希，`revision` 覆盖所选范围内的内容，`size` 为原始字节数，`details` 仅供本机预览。墓碑的 `deleted` 为真，`read` 返回 `None`，`apply` 接收 `None`，并返回除本项外是否还引出其他配置变化。正文投影、原件挂接和权限条件见[业务范围](../cloudData/readme.md#业务范围)。

```rust
pub(super) fn list(db: &Connection, files: &ScopedFiles, settings: &LifeCloudSettings, scope: &str, preview: bool) -> Result<BTreeMap<String, Item>>
pub(super) fn read(db: &Connection, files: &ScopedFiles, settings: &LifeCloudSettings, scope: &str, item: &Item) -> Result<Option<Vec<u8>>>
pub(super) fn apply(db: &Connection, files: &ScopedFiles, settings: &LifeCloudSettings, scope: &str, item: &Item, content: Option<&[u8]>) -> Result<bool>
```
