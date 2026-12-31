# WNote 接入 EdgeEver 的同步评估

> **2026-12-31 决定暂缓接入。** 当前优先完善 WNote 本地功能。以下研究和体积估算留作后续选型参考，尚未确定同步后端。

2026-12-31 · WNote 0.4.2，提交 `86f4a43` · [EdgeEver v2.84.0](https://github.com/tianma-if/edgeever/releases/tag/v2.84.0)，标签与取样时 main 均为 [`75690e68`](https://github.com/tianma-if/edgeever/commit/75690e6848e17b33ac0a34cd1ee9498153a962c1)。

**建议保留 WNote 本地 Markdown 和单 EXE，增加默认关闭的 EdgeEver 连接选项。** 第一版只对接普通 Markdown、标题、多层标签路径、回收站和本地资源。服务端原有接口已覆盖这些操作，预计无需修改。跨端能否无损编辑，要先用隔离的网页端往返测试确认。

## 1. Windows 客户端如何工作

```text
Windows 端 Rust 辅助进程（SQLite 和待发队列）
   ↕ 本机 JSON 消息
Windows 端 Electron 中的 TypeScript 同步逻辑 ── HTTP ──┐
网页端本地镜像与同步队列                     ── HTTP ──┤→ EdgeEver 原版服务端
WNote 可选后台同步任务（建议）               ── HTTP ──┘
```

- Windows 版复用网页界面。Rust 进程名为 `edgeever-sidecar.exe`，负责本机读写与队列状态。复制它不能得到完整的联网同步功能。网页端通过自己的本地镜像调用同一组服务端接口。[桌面结构](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/apps/desktop/README.md#L1-L5) · [进程入口](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/apps/desktop/src/main/main-sidecar-and-storage.mjs#L267-L316) · [Rust 通信](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/crates/desktop-sidecar/src/main.rs#L216-L240) · [网页镜像](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/apps/web/src/lib/local-mirror.ts#L184-L276) · [两端调度差异](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/apps/web/src/hooks/useWorkspaceRuntimeEffects.ts#L227-L249)
- 普通笔记采用离线队列和 HTTP 拉取。连续编辑可在停笔 30 秒后同步，部分队列事件立即触发。重联、重新聚焦、页面再次可见及手动刷新可提前触发。可见窗口约每 5 分钟尝试刷新，后台刷新可能因待处理修改跳过。两端持续打开时不能承诺秒级可见，未看到普通正文按字符实时协作的机制。[时间参数](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/apps/web/src/lib/workspace-refresh.ts#L7-L9) · [触发事件](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/apps/web/src/hooks/useWorkspaceSyncLifecycle.ts#L43-L158) · [跳过条件](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/apps/web/src/lib/workspace-refresh.ts#L138-L165)
- 桌面端将修改写入 SQLite，同一篇的连续修改可以合并。发送时先创建本地新增的笔记本和笔记，拿到云端 ID，再处理附件与剩余修改。成功按队列版本确认，网络失败退避，真实并发编辑转为冲突。没有待发或发送中的操作时才拉取；已标为失败或冲突的项目不必让整个库一直停住。[合并队列](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/crates/desktop-sidecar/src/main.rs#L16-L81) · [确认版本](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/crates/desktop-sidecar/src/sync/outbox.rs#L74-L99) · [推送顺序](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/apps/web/src/lib/desktop-sync.ts#L745-L815) · [错误分类](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/apps/web/src/lib/desktop-sync.ts#L555-L580)

### 协议中决定工作量的部分

| 场景 | 实际行为及 WNote 要点 |
| --- | --- |
| 首次建立镜像 | GET `/api/v1/sync/bootstrap` 通过 `afterId` 翻页，保存第一页的 `snapshotCursor` 和 `syncIdentity`。全部完成后从这个游标补拉初始化期间的变化。[客户端](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/apps/web/src/lib/desktop-sync.ts#L636-L696) |
| 后续更新 | GET `/api/v1/sync/changes?cursor=…`，服务端按变更 ID 分页，同页同实体保留最终状态。普通笔记通常返回整篇内容。按响应的 `cursor` 和 `hasMore` 前进，不能把 `serverCursor` 当成本页已落地位置。身份变化或游标回退要重新核对，保留本地待发。[变更路由](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/apps/api/src/sync-routes.ts#L248-L394) · [重置条件](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/packages/shared/src/sync.ts#L236-L250) |
| 新建与更新 | POST `/api/v1/memos` 由服务器分配 ID。修改正文先 POST `/api/v1/memos/{id}/edit-sessions`，再 PATCH `/api/v1/memos/{id}`。核对上次成功同步的版本和哈希，再带上 `editSessionId`、`expectedRevision`、`expectedContentHash`。缺少条件可能返回 428，并发变化可能返回 409。拿到新会话不可直接覆盖旧基准。[写入规则](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/apps/api/src/memo-write-service.ts#L409-L473) · [客户端冲突处理](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/apps/web/src/lib/desktop-sync.ts#L246-L291) |
| 删除与恢复 | 笔记进回收站可能是 upsert 加 `isDeleted`，物理删除才是 delete。删除接口不提供同样的正文版本保护。首版不自动永久删除，文件意外缺失、权限丢失和远端查询不到都不能直接传播为删除。[触发器](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/migrations/0013_mobile_sync_changes.sql#L15-L21) · [删除与恢复](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/apps/api/src/memo-routes.ts#L508-L555) |
| 附件 | 有普通上传、分片上传、下载和元数据接口。Windows 端先暂存再替换链接。附件本身可原位更新，不能只看正文游标。[暂存与回写](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/apps/web/src/lib/desktop-sync-staged.ts#L199-L284) · [附件原位更新](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/apps/api/src/resource-service.ts#L460-L535) |

## 2. WNote 如何接入

**默认推荐独立的 EdgeEver 用户空间。** 同步只在用户主动配置后开启。若服务端支持，可为 WNote 建独立用户，使用该用户的 API Token 和专用笔记本。Windows 客户端原本使用登录会话；WNote 可优先验证 Bearer API Token，减少登录界面和会话管理。令牌存当前用户的 Windows 凭据保护区，不放入库、备份、日志和便携配置。[认证实现](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/apps/api/src/auth-service.ts#L395-L424) · [Windows DPAPI](https://learn.microsoft.com/en-us/windows/win32/api/dpapi/nf-dpapi-cryptprotectdata)

- **独立空间，允许读取整个工作区**。可使用两条同步接口。它们要求 `read:notebooks` 和 `read:memos`，笔记写入、资源读取和上传另按操作授权。仅在客户端选中一本无法缩小服务端已授予的读取范围。[限制条件](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/apps/api/src/sync-routes.ts#L141-L166)
- **混用已有空间，仅授权一本**。上述两个接口对受笔记本限制的令牌返回 403。可以改用 `GET /api/v1/memos?notebookId=…` 分页列摘要，再取有变化的详情，另查回收站。几百篇可行，但要额外维护核对逻辑，无法依靠列表缺项证明永久删除。两种模式建议第一版只做一种。[列表入口](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/apps/api/src/memo-routes.ts#L172-L195) · [摘要字段](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/apps/api/src/memo-list-service.ts#L112-L139)

| WNote 现有内容 | 对接方式和保护措施 |
| --- | --- |
| 每篇有稳定 ID，正文在磁盘 | 一篇只映射一个远端 memo ID。改名仍沿用映射。以本地库、服务地址、账号和工作区隔离记录。只同步正式保存或确认接纳的正文，保留未提交草稿，外部标签页不上传。 |
| 多层标签 | 一篇只归一个远端 notebook，向 `tags` 传完整路径，如 `["test 1/test2","test 1/test3"]`。本地恢复层级，空节点、顺序和父级汇总留在 WNote。服务端会去掉开头的 #，去重后最多留 24 项，标题上限 160。预检查并提示，不能静默截断。[标签归一化](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/packages/shared/src/content.ts#L702-L715) · [字段约束](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/packages/shared/src/schemas.ts#L46-L69) |
| 普通 Markdown 和网页富文档 | 可单发 `contentMarkdown`，服务端可生成 Tiptap JSON。远端哈希涵盖两种表示，另存服务端原值，不能用本地文件摘要代替。只改标签就只发元数据。白板、特殊表格、嵌入组件以及无法确认可逆的富文档保持只读，提供在网页中打开。[创建](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/apps/api/src/memo-write-service.ts#L229-L243) · [更新转换](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/apps/api/src/memo-write-service.ts#L521-L536) · [标签独立更新](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/apps/api/src/tag-service.ts#L104-L146) |
| 截图和一般附件 | 本地保留 `assets/<笔记ID>/文件名`，仅在传输副本中替换为 `/api/v1/resources/<资源ID>/blob`。入库时还原安全相对路径，保留附件原始字节。只上传用户明确纳入管理的资源，不跟随任意绝对路径或外链。[资源地址](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/apps/web/src/lib/desktop-resources.ts#L20-L57) |

## 3. 代码量和体积预算

### 已测量的对照

正式版 `dist/WNote.exe` 为 **12,694,528 字节（12.11 MiB）**。在独立临时目录取同一 WNote 提交，使用相同路径、Rust 1.101.0、Windows x64 GNU、LLVM-MinGW 和现有 release 配置（opt-level 2、thin LTO、strip、4 个代码生成单元）离线编译两个版本。

| 对照 | 原始 EXE 字节 | 单独对 EXE 做 Deflate 的字节 |
| --- | ---: | ---: |
| A · 无改动副本 | 12,696,064 | 6,184,239 |
| B · 增加代表性同步代码 | 12,815,872 | 6,216,522 |
| B 减 A | **119,808（117 KiB，0.94%）** | **32,283（31.53 KiB）** |

B 为格式化后 376 个非空行，另加两行入口。包括设有响应大小限制的 WinHTTP 收发、快照和增量响应、笔记及笔记本模型、PATCH 序列化、部分分页和 SQLite 游标、待发与冲突暂存。以 `black_box` 保留函数指针，并检查 PE 导入表新增 10 个 WINHTTP.dll 函数及关键 SQL、协议字段。两个程序的资源节均为 167,936 字节。正式版与 A 相差 1,536 字节，只用同目录 A/B 相减。Deflate 仅针对 EXE，不代表正式 ZIP。

**这个对照只验证链接后的体积。** 样本没有运行或访问网络，没有完整认证、转换、冲突恢复、附件和 UI。它不代表完整功能的上限或下限。临时副本已清理。没有测量启用同步后的运行内存、网络延时和实际流量。

### 完整功能的工程估算

估算范围为 WNote 客户端新增 Rust 逻辑和少量 SQL，按非空、非纯注释代码行估计，不含测试、第三方库、服务端、Electron 和富文档编辑器。以下只选一种权限模式，复用现有 SQLite、JSON、摘要、Markdown 链接识别和系统网络能力。

| 模块 | 估算行数 |
| --- | ---: |
| WinHTTP、令牌存取、超时和请求限制 | 350–600 |
| 分页、协议对象、快照和增量应用 | 550–900 |
| 本地映射、持久队列、重试和重启恢复 | 650–1,050 |
| 保存边界、标签、冲突副本与回收站 | 550–850 |
| 账户绑定、同步状态、冲突界面 | 450–750 |
| 后台运行、取消、切库与托盘调度 | 250–450 |
| **普通 Markdown 双向同步小计** | **2,800–4,600** |
| 图片和普通附件、流式传输、链接映射与复核 | 1,100–1,900 |
| **含附件合计** | **3,900–6,500** |

建议另留约 1,500–3,000 行测试。仅正文和标签的候选版本估计增加 **0.35–0.80 MiB**；包含常规图片和普通附件的候选版本合计估计增加 **0.55–1.30 MiB**，以当前 EXE 推算约 **12.66–13.41 MiB**。后者已包含前者。未计入对所有富文档无损回写、多账号并行、实时协作、保留全部历史或大文件跨重启分片续传。

估算依据有两组。其一，按 v2.84.0 的 [桌面调度](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/apps/web/src/lib/desktop-sync.ts)、[暂存](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/apps/web/src/lib/desktop-sync-staged.ts)、[问题分类](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/apps/web/src/lib/desktop-sync-issues.ts)、[镜像](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/crates/desktop-sidecar/src/sync.rs)、[应用变更](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/crates/desktop-sidecar/src/sync/apply.rs)、[队列](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/crates/desktop-sidecar/src/sync/outbox.rs) 六个文件合计 2,784 个物理行，去掉空行和以 // 起始的整行注释约 2,573 行。还不含通用 HTTP 客户端、数据库入口、编辑器与完整界面。其二，A/B 对照测得传输、主要协议类型与一部分 SQLite 操作的边际体积。在此基础上按需增加业务逻辑、文件流、界面和错误处理的预算。没有按行数直接换算成字节。新增序列化类型、静态网络库和复制的模型可能明显改变结果，应在同一提交上做开关前后的 release 对照。

## 4. 建议优先做的优化

1. **复用现有原生能力。** 使用 [WinHTTP](https://learn.microsoft.com/en-us/windows/win32/winhttp/about-winhttp) 和系统 TLS，复用 [WNote 依赖](./Cargo.toml) 中的 rusqlite、serde、serde_json、sha2。用 Cargo 功能开关保留纯离线构建；含同步的单文件版在未配置时不启动网络任务。网络只在后台按需工作，不阻塞首帧、打字、切换标签或退出。将 EdgeEver 协议与笔记存储分开，保留将来另接 Inkstone 的空间。
2. **离线队列只记必要信息。** 在 [正式保存](./src/store.rs) 和 [磁盘扫描接纳](./src/store/sync.rs) 的元数据提交中写入同步意图，保存稳定 ID、待发版本和上次远端基准。连续保存同篇可合并；上传中再次修改则增加队列版本，旧回执只确认旧版本。磁盘和 SQLite 无法靠一个数据库事务共同提交，沿用安全文件发布和重启核对。远端写入记录来源和摘要，避免文件监控触发回传循环。
3. **减少重复提交。** 大批量首传可试 `POST /api/v1/imports/memos`。每批最多 25 条，支持 dryRun，固定一次导入的 UUID 和每篇的 externalId 以便去重。500 篇在不重试时最少 20 个导入请求，附件另算。此接口只用于创建；重复项跳过，后续编辑走带版本校验的 PATCH。普通创建超时先对账，不能盲目重试。[导入路由](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/apps/api/src/import-routes.ts#L14-L65) · [去重逻辑](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/apps/api/src/memo-service.ts#L140-L224)
4. **拆分正文、标签与资源的校验。** 服务端正文摘要不含标签，批量改标签可以只动标签和更新时间；比较标题、原始标签集合、归属和删除状态。附件按资源 ID 记录大小、更新时间、可用的摘要和本地路径，按需或低频检查 metadata。小图可后台预取，大文件在打开时流式下载，下载完校验后原子替换。若两端都改，保留双方。首版遇超限文件明确显示未同步，避免正文里留下不可用的资源地址。[标签变动](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/apps/api/src/tag-service.ts#L104-L146) · [资源元数据](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/apps/api/src/resource-routes.ts#L387-L419) · [普通上传限制](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/apps/api/src/resource-routes.ts#L164-L179) · [分片参数](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/apps/api/src/resource-upload-service.ts#L28-L29)
5. **控制唤醒频率。** Ctrl+S 只等本地安全保存，后台合并数秒内的连续请求。启动完成、重联及窗口重获焦点时尝试补拉。空闲和托盘时降频，失败使用退避。服务端每页最多 200 条，另有正文长度预算。分批持久化安全检查点，对尚未处理完的数据保留重放能力。只解析业务所需字段，避免把每篇完整 JSON 都长期保存在内存里。

## 5. 验证范围与下一步

**已做的本地实验。** 在内存 SQLite 中创建简化表，载入原始 [0013 迁移触发器](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/migrations/0013_mobile_sync_changes.sql)，运行原版 [游标查询](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/apps/api/src/sync-routes.ts#L261-L283)。合成两个工作区的数据。笔记新增、只改标签、软删除均产生 upsert，永久删除产生 delete，单独修改简化资源表没有触发这套变更。工作区 A 能跳过 B 占用的序号。

第二组用 500 篇不同 ID 的合成笔记，每篇 10 KiB ASCII，分别填入 Markdown、纯文本和最小段落 JSON。按源码在本地模拟每页最多 200 条、同页合并、三列长度合计约 2 MiB 的软预算。7 页各 68 条，最后 24 条，共 8 页，500 个 ID 无重复遗漏。SQLite 对文本使用字符长度，不能把这个预算直接解释成中文传输字节数。此实验没有运行完整 Worker、Docker、原版 Windows 客户端或真实账号，不代表线上吞吐或所有迁移组合下的行为。[分页规则](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/apps/api/src/sync-routes.ts#L53-L87) · [长度计算](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/apps/api/src/sync-routes.ts#L135-L139)

**接入前的关键验收。** 先在独立测试实例及临时库里，用普通中文 Markdown、代码围栏、表格、任务列表、双标签、截图和 PDF 做 WNote → 网页端编辑 → WNote 的闭环。必须验证断网重启、同篇并发修改、上传成功但回执丢失、只改附件、只改标签、库切换和恢复旧备份。首次绑定先预览待增改删清单，恢复旧库后暂停推送并重新核对。不能无损往返的内容保持只读。

**与 Inkstone 的选择。** [此前的 Inkstone 调研](./Windows-多层标签树笔记-第一阶段技术方案.md) 验证了该项目的本地服务实验。EdgeEver 的优势是可参考成熟桌面端离线队列和已有网页端；复杂性在富文档、权限范围和资源一致性。现有证据不足以断言它对纯 Markdown 的往返更好。建议先验证上述闭环，再决定默认后端，不在同一库同时启用两个写入端。

**复用边界。** 本次审查的 EdgeEver 根仓库标注 [AGPL-3.0](https://github.com/tianma-if/edgeever/blob/75690e6848e17b33ac0a34cd1ee9498153a962c1/LICENSE)。建议按服务接口独立编写 Rust 适配层，不直接复制上游实现。如将来引入或修改上游代码，再针对实际分发方式复核许可。当前没有修改 WNote 源码、EXE、真实笔记库或任何线上服务。
