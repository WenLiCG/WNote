# Windows 多层标签树笔记 · 第一阶段技术方案

2026-12-30　｜　架构评审稿　｜　仅研究，待确认后才进入开发

**建议选 Antheia 的 Markdown 编辑组件和它适配过的 CPUI，另建轻量 Windows 外壳。采用 SQLite 管理笔记原文、标签关系和持久草稿，图片及附件放本地普通文件。分类只由多层 Tag 决定。** 首版不带账号、联网更新、远程图片下载或同步运行时。

最关键的产品决定是让一篇笔记只有一个稳定 ID。比如《设备点检》同时挂在 `工作/苏州/产线A`、`工作/安全` 和 `本周待办` 下。点「工作」只看到它一次，从「本周待办」再打开会回到同一篇和同一处光标。把「苏州」改成「苏州工厂」不会挪动文件或复制图片。删除「本周待办」这条分类仍保留原笔记。要删除笔记，必须单独执行「移到回收站」。

这个决定改变了底座选择。按几百篇、常用一页、偶尔多开的工作方式，最常用的是切换正文、改标签、恢复草稿。Winc 的超大文件和项目树很出色，前者只在少量极端输入下有优势，后者无法直接表达一篇多处归类。Antheia 能把编辑主链独立拿出，保留源码映射、事务、排版、命中和输入法之间的配合。**Antheia 的主要风险是复杂文档首次排版和内存。能否做到足够快，必须在 P0 用同口径验证。**

### 阅读路线

- 想确认产品行为，先看第 1、4、5 节。
- 想判断选型依据，重点看第 2、3、7 节。原始测量另见 [Windows 原版实测 CSV](./Windows-原版实测.csv)。
- 想判断现有 Inkstone 能否直接接入，看第 6 节。风险与开工条件在第 8、9 节。

文中的**源码核实**指固定提交处可复查的行为。**本机实测**只覆盖列明的发布版、脚本或本地模拟环境。其余方案、默认值和预算均为**建议或推断**。没有新软件的实测成绩。

## 1　先定义树、标签页和保存的行为

### 1.1　树由 Tag 构成

建议左侧显示「全部笔记、未分类、标签树、回收站」，右侧为编辑区。标签下可直接展开子标签和**直接关联**的笔记，点标签名打开该分支的去重结果列表。列表在左侧切换或临时展开，无需永久占用第三栏。搜索时保留所在分支和面包屑，清空搜索还原展开状态。标签是分类，标签页是当前打开的文档，两者在界面上分别叫「标签」和「标签页」。

| 操作 | 建议语义与验收 |
|---|---|
| 建树 | 一个标签节点只有一个父节点，笔记可关联任意多个节点。允许空分支、父节点直接挂笔记、不同父级同名。禁止环和同级重名。 |
| 查父级 | 默认含当前节点和全部后代，按笔记 ID 去重。支持「仅本级」。父级计数按集合并集，不把子项数字直接相加。 |
| 多选筛选 | 默认「同时满足」，可切换「命中任一」。先对每个所选分支求并集，再在分支之间做交集或并集。结果与正文搜索取交。 |
| 新建与拖动 | 在一个标签下新建就绑定该标签。从列表拖笔记到标签默认增加关联，拖动标签节点才是整支移动。「移出当前标签」只解除直接关联，若来自子级须明确显示实际来源。 |
| 排序与改名 | 同级标签手动排序，直接挂载的笔记可在不同标签中各有次序。汇总列表默认按最近修改。改名、合并、移动前列出影响篇数、冲突和需改动的文内标签，允许取消。 |
| 删除 | 默认「移除标签，子级上移」，同名冲突先处理。另提供明确的「移除整支标签」。都不删除笔记、图片或其他标签，失去全部关联的笔记进入未分类。删除整篇才会从所有分支消失。 |

例如 P 仅挂 `工作/项目甲`，Q 同时挂 `工作/项目甲` 和 `工作/项目乙`，R 仅挂 `工作`。甲显示 2，乙显示 1，「工作」汇总 3、仅本级 1，甲与乙交集只有 Q。把甲移到「归档」后，Q 仍在「工作」下，P 不再出现。该例应固定为自动化回归样本，额外覆盖 `工作` 与 `工作室` 的边界。

### 1.2　一个可复用标签页，按需固定其他页

| 场景 | 建议行为 |
|---|---|
| 初次启动、普通单击 | 初始一个可复用页。单击笔记在此页切换，保留前一篇的草稿、光标和滚动位置。连续打开 100 篇仍只用一个常规页。 |
| 右键「在新标签页打开」 | 保留当前页，另开独立页。切换其他笔记不覆盖这些页。若该笔记已开，从任意标签进入都直接激活同一页。 |
| 拖入标签栏 | 每个外部文件开独立页，默认不入库。Markdown 和纯文本可编辑，图片可查看，其他二进制显示文件信息和明确的打开/导入动作。重复路径聚焦原页，批量拖入保持顺序。 |
| 拖入正文 | 图片插图，普通文件插附件链接，区分标签栏落点。外部文档添加资源须明确保存位置或先导入，临时资源由草稿持有。 |
| 单独关闭 | 干净页直接关。有未提交修改时允许「保存 / 不保存 / 取消」。保存失败留在原页。不保存只丢本次草稿，绝不回滚先前已确认保存的内容。 |
| 点 × 或 Alt+F4 | 建议默认隐藏到托盘，立即请求草稿落盘，不询问保存。托盘双击恢复，右键可打开、退出。托盘注册失败保留任务栏窗口，避免进程无法找回。 |
| 真正退出、下次启动 | 菜单或托盘「退出」刷新所有草稿和会话后结束进程，无例行询问。重开恢复页序、活动页、是否独立、选区、滚动锚点、编辑模式和树状态，先恢复活动页。外部文件和未命名内容也恢复，绝不因退出覆盖外部原件。 |
| 异常 | 磁盘满、库只读、外部文件被改或消失时保留恢复副本。主动退出且最后一份改动无法持久化时阻止静默丢失，提供重试和另存。注销、断电不能依赖最后一刻写盘。 |

**选择的保存语义**是把「可恢复」和「已保存」分开。编辑自动写持久草稿，Ctrl+S 提交正式版本。库内未显式保存的最新草稿也参与列表、搜索和恢复，脏页切走后仍能在「草稿」中找到。退出不自动提交外部文件。这样单页的「不保存」有明确含义。若未来改成库内自动提交，单关已提交页便不再询问。以上是依据 Notepad++ 式需求提出的默认值。

Windows 端用 `Shell_NotifyIconW` 管理托盘图标，Explorer 重启后收到 `TaskbarCreated` 重新注册。系统结束会话按 `WM_QUERYENDSESSION` 和 `WM_ENDSESSION` 区分处理，不把注销拦成最小化。用每库单实例和本地进程通信把第二次打开请求送回原窗口。[通知图标](https://learn.microsoft.com/en-us/windows/win32/api/shellapi/nf-shellapi-shell_notifyiconw) · [任务栏重建](https://learn.microsoft.com/en-us/windows/win32/shell/taskbar) · [系统注销](https://learn.microsoft.com/en-us/windows/win32/shutdown/wm-queryendsession)

## 2　源码审查、继承关系及许可

### 2.1　审查范围

本次实际检出了三个仓库，扫描全仓清单、清单依赖、版本、源文件和测试入口，沿编辑、排版、存储、标签、会话及同步调用路径重点精读。文件计数包含测试和仓库内随附代码，不代表逐行读完，也不能代替链接产物分析。

| 项目 | 固定的源码快照 | 覆盖统计 | 真实运行边界 |
|---|---|---|---|
| Winc | [dev · 74505b3f](https://github.com/DEEIX-AI/winc/tree/74505b3f9768c1325d2309ea5597ac07cb7b75ad) | 2,414 个跟踪文件，1,978 个 Rust 文件，738,803 行 | Windows 测的是 [v0.4.0 · 4b1a55e](https://github.com/DEEIX-AI/winc/releases/tag/v0.4.0)，与审查快照相差 950 个文件 |
| Antheia | [main · aa355bb3](https://github.com/zzhlunark/antheia/tree/aa355bb38efc5c689360332edb6a7bf330aabb7a) | 926 个跟踪文件，710 个 Rust 文件，228,009 行，其中 348 个 Rust 文件在 vendor/cpui | Windows 测的是 [v0.3.1 · f3422f1](https://github.com/zzhlunark/antheia/releases/tag/v0.3.1)，与审查快照相差 568 个文件 |
| Inkstone | [main · f59087f6](https://github.com/shuaiplus/inkstone/tree/f59087f66e8c524c465eb7a7ec9ab7883057af02) | 255 个跟踪文件，222 个 TS/TSX 文件，54,926 行 | 0.8.0 源码自带单测和本地 Worker，D1/R2 模拟，未接入真实服务 |

### 2.2　Winc 有哪些值得借鉴

- **编辑与渲染。** Rust workspace 把无界面文档、文件后端、搜索、预览、排版和窗口分开。winit 处理窗口，CPUI Render 做字形与 CPU 合成。普通 UTF-8 文件可流式读入 Ropey，Markdown 使用 pulldown-cmark 的偏移事件并保留源码锚点。全区可编辑预览直接改原文，普通段落可只露出光标附近的语法标记。中文输入有文档跟踪、预编辑与候选窗处理。[依赖](https://github.com/DEEIX-AI/winc/blob/74505b3f9768c1325d2309ea5597ac07cb7b75ad/Cargo.toml#L13-L49) · [读取](https://github.com/DEEIX-AI/winc/blob/74505b3f9768c1325d2309ea5597ac07cb7b75ad/crates/winc-editor/src/document/disk/load.rs#L378-L409) · [映射](https://github.com/DEEIX-AI/winc/blob/74505b3f9768c1325d2309ea5597ac07cb7b75ad/crates/winc-preview/src/markdown.rs#L33-L98) · [露标记](https://github.com/DEEIX-AI/winc/blob/74505b3f9768c1325d2309ea5597ac07cb7b75ad/crates/winc-preview/src/markdown/reveal.rs#L1-L26) · [IME](https://github.com/DEEIX-AI/winc/blob/74505b3f9768c1325d2309ea5597ac07cb7b75ad/crates/winc-app/src/app/input/keyboard/ime.rs#L122-L248)
- **性能策略。** 先局部重解析，复杂结构退回全文。根据历史成本估算是否在 UI 执行，约 4 ms 是决策阈值，后台仍可能拼接全文。结果按文档和版本验收。超过 512 个顶层块可释放远区绘制项。文字没变的重排能分帧。首次排版仍可能遍历所有块。[解析调度](https://github.com/DEEIX-AI/winc/blob/74505b3f9768c1325d2309ea5597ac07cb7b75ad/crates/winc-app/src/app/preview/markdown.rs#L725-L887) · [窗口回退](https://github.com/DEEIX-AI/winc/blob/74505b3f9768c1325d2309ea5597ac07cb7b75ad/crates/winc-preview/src/markdown/incremental.rs#L1-L33) · [缓存策略](https://github.com/DEEIX-AI/winc/blob/74505b3f9768c1325d2309ea5597ac07cb7b75ad/crates/winc-app/src/app/preview/markdown/laid.rs#L103-L151) · [块遍历](https://github.com/DEEIX-AI/winc/blob/74505b3f9768c1325d2309ea5597ac07cb7b75ad/crates/winc-app/src/app/preview/markdown/laid.rs#L484-L587)
- **大文件是另一条路径。** 本地文件严格大于 16 MiB 后使用磁盘原文、行索引和 piece table。超长行可触发只读及行内访问限制。大文件中的 Markdown 不提供这一即时预览，因此附件所述 18.22 MiB 打开时间不能证明相同大小文档的即时排版性能。[阈值](https://github.com/DEEIX-AI/winc/blob/74505b3f9768c1325d2309ea5597ac07cb7b75ad/crates/winc-search/src/file.rs#L7-L27) · [片段表](https://github.com/DEEIX-AI/winc/blob/74505b3f9768c1325d2309ea5597ac07cb7b75ad/crates/winc-editor/src/document/large.rs#L1-L6) · [预览判定](https://github.com/DEEIX-AI/winc/blob/74505b3f9768c1325d2309ea5597ac07cb7b75ad/crates/winc-editor/src/document/preview.rs#L266-L281)
- **组织和恢复。** 可见行扁平化、分批可取消搜索、让脏缓冲覆盖磁盘结果、备份与窗口会话分开，均值得借鉴。预览页有复用条件，退出为了安全仍可能提示，工作区文件树也没有笔记多标签关系。[树](https://github.com/DEEIX-AI/winc/blob/74505b3f9768c1325d2309ea5597ac07cb7b75ad/crates/winc-editor/src/workspace/tree.rs#L26-L46) · [项目搜索](https://github.com/DEEIX-AI/winc/blob/74505b3f9768c1325d2309ea5597ac07cb7b75ad/crates/winc-editor/src/workspace/project_search.rs#L1-L39) · [复用页](https://github.com/DEEIX-AI/winc/blob/74505b3f9768c1325d2309ea5597ac07cb7b75ad/crates/winc-app/src/app/workspace/files.rs#L312-L349) · [退出](https://github.com/DEEIX-AI/winc/blob/74505b3f9768c1325d2309ea5597ac07cb7b75ad/crates/winc-app/src/app/lifecycle/closing.rs#L233-L254) · [备份](https://github.com/DEEIX-AI/winc/blob/74505b3f9768c1325d2309ea5597ac07cb7b75ad/crates/winc-app/src/app/lifecycle/backup.rs#L1-L38)
- **裁剪的实际代价。** app、editor、layout 三份 Cargo 清单都声明了 winc-lsp，按 `src/**/*.rs` 搜索 `winc_lsp` 标识符分别命中 75、8、0 个文件。Markdown 打开链接和补全都涉及相关类型。仅隐藏菜单不能保证去依赖，单凭 Cargo 声明也不能证明某段代码已经链接。裁剪时须核对目标平台特性树、符号及 EXE 差值。[app](https://github.com/DEEIX-AI/winc/blob/74505b3f9768c1325d2309ea5597ac07cb7b75ad/crates/winc-app/Cargo.toml#L11-L35) · [editor](https://github.com/DEEIX-AI/winc/blob/74505b3f9768c1325d2309ea5597ac07cb7b75ad/crates/winc-editor/Cargo.toml#L11-L23) · [layout](https://github.com/DEEIX-AI/winc/blob/74505b3f9768c1325d2309ea5597ac07cb7b75ad/crates/winc-layout/Cargo.toml#L11-L21) · [链接入口](https://github.com/DEEIX-AI/winc/blob/74505b3f9768c1325d2309ea5597ac07cb7b75ad/crates/winc-app/src/app/preview/markdown.rs#L980-L988)

### 2.3　Antheia 最有价值的是编辑主链

1. **原文、事务和撤销。** `antheia-text` 以 Ropey 和 UTF-8 字节坐标工作，撤销按操作分组，历史设有 8 MiB 和 500 步预算。`antheia-md` 解析块、行内元素和源区间，启用表格、任务列表、脚注、YAML、数学与 Wiki 链接等扩展。`antheia-typeset` 向外请求字形测量。引擎把点击、光标、选区和排版放在同一坐标模型中，能无窗口测试。[缓冲](https://github.com/zzhlunark/antheia/blob/aa355bb38efc5c689360332edb6a7bf330aabb7a/crates/antheia-text/src/buffer.rs#L1-L17) · [撤销](https://github.com/zzhlunark/antheia/blob/aa355bb38efc5c689360332edb6a7bf330aabb7a/crates/antheia-text/src/history.rs#L16-L36) · [语法](https://github.com/zzhlunark/antheia/blob/aa355bb38efc5c689360332edb6a7bf330aabb7a/crates/antheia-md/src/syntax.rs#L8-L19) · [引擎](https://github.com/zzhlunark/antheia/blob/aa355bb38efc5c689360332edb6a7bf330aabb7a/crates/antheia-engine/src/lib.rs#L1-L14) · [属性测试](https://github.com/zzhlunark/antheia/blob/aa355bb38efc5c689360332edb6a7bf330aabb7a/crates/antheia-engine/src/tests/props.rs#L39-L50)
2. **同步解析保持状态一致，但单次工作量需要限制。** 编辑后同步尝试局部重解析，局部窗口传入 `usize::MAX`，失败即全量。布局可共享未变块，但仍遍历顶层块。源码模式也取整篇文本并分块。仅切换上游模式无法解决极长文档。原有的性能单测使用模拟测量，不能代替真实中文字体与显示。[增量](https://github.com/zzhlunark/antheia/blob/aa355bb38efc5c689360332edb6a7bf330aabb7a/crates/antheia-engine/src/parse.rs#L9-L33) · [排版](https://github.com/zzhlunark/antheia/blob/aa355bb38efc5c689360332edb6a7bf330aabb7a/crates/antheia-engine/src/layout.rs#L220-L281) · [源码](https://github.com/zzhlunark/antheia/blob/aa355bb38efc5c689360332edb6a7bf330aabb7a/crates/antheia-engine/src/source.rs#L94-L108) · [模拟测量](https://github.com/zzhlunark/antheia/blob/aa355bb38efc5c689360332edb6a7bf330aabb7a/crates/antheia-engine/src/tests/perf.rs#L1-L14)
3. **Windows 适配要保留。** 仓内 CPUI 是带补丁的 0.4.3，含帧外字宽、逐字绘制、剪贴板和满足条件时的滚动像素搬移。Windows 不透明窗口沿用 softbuffer。不要直接换成同版本公共包。拖放路径事件不足以保证精确区分标签栏与正文，须校准真实落点和 DPI。[补丁](https://github.com/zzhlunark/antheia/blob/aa355bb38efc5c689360332edb6a7bf330aabb7a/vendor/cpui/PATCH.md#L3-L17) · [拖入事件](https://github.com/zzhlunark/antheia/blob/aa355bb38efc5c689360332edb6a7bf330aabb7a/vendor/cpui/cpui/src/app/view.rs#L1526-L1539) · [静态 CRT](https://github.com/zzhlunark/antheia/blob/aa355bb38efc5c689360332edb6a7bf330aabb7a/.cargo/config.toml#L6-L10)
4. **不能原样照用会话。** 每页持有自己的编辑状态和基础文本，已有路径去重、单页询问、定时草稿和外部变更检查，但原有工作区树按路径构造，窗口关闭仍可能询问，定时保存会写原文件。组字会临时写进缓冲，代次变化又可触发保存，存在未上屏串被误保存的静态风险，尚未用真实中文 IME 证实。[标签页](https://github.com/zzhlunark/antheia/blob/aa355bb38efc5c689360332edb6a7bf330aabb7a/crates/antheia-app/src/shell/tabs.rs#L273-L385) · [目录](https://github.com/zzhlunark/antheia/blob/aa355bb38efc5c689360332edb6a7bf330aabb7a/crates/antheia-app/src/shell/folders.rs#L103-L146) · [恢复](https://github.com/zzhlunark/antheia/blob/aa355bb38efc5c689360332edb6a7bf330aabb7a/crates/antheia-app/src/shell/recovery.rs#L12-L69) · [组字](https://github.com/zzhlunark/antheia/blob/aa355bb38efc5c689360332edb6a7bf330aabb7a/crates/antheia-view/src/view.rs#L123-L153) · [写回调度](https://github.com/zzhlunark/antheia/blob/aa355bb38efc5c689360332edb6a7bf330aabb7a/crates/antheia-app/src/shell/mod.rs#L373-L402)
5. **媒体层是减重重点。** view 直接依赖 media，后者引入 resvg 和 HTTP 客户端。图片加载与缩放可分别生成线程、保留原始位图。单张 4096 × 4096 的 RGBA8 像素就占 64 MiB，尚未计临时解码和缩略图。需在构建图移除远程分支，改为全局调度。[view 依赖](https://github.com/zzhlunark/antheia/blob/aa355bb38efc5c689360332edb6a7bf330aabb7a/crates/antheia-view/Cargo.toml#L9-L15) · [媒体依赖](https://github.com/zzhlunark/antheia/blob/aa355bb38efc5c689360332edb6a7bf330aabb7a/crates/antheia-media/Cargo.toml#L8-L12) · [文件与 URL](https://github.com/zzhlunark/antheia/blob/aa355bb38efc5c689360332edb6a7bf330aabb7a/crates/antheia-media/src/lib.rs#L16-L34) · [解码调度](https://github.com/zzhlunark/antheia/blob/aa355bb38efc5c689360332edb6a7bf330aabb7a/crates/antheia-view/src/images.rs#L79-L179)

### 2.4　Inkstone 是领域模型和协议的参考

Web 栈用 React、Zustand、CodeMirror 6、markdown-it。编辑器装饰未编辑区域，改动触及的旧渲染块立即失效，约 90 ms 空闲后重解析。客户端有 IndexedDB 缓存、离线待发送队列、冲突副本和单独加载正文的机制。服务层由 Hono 路由、Workers、D1、可选 R2/KV 及 Durable Objects 组成。同步实体是笔记、目录和标签，附件另行处理。[依赖](https://github.com/shuaiplus/inkstone/blob/f59087f66e8c524c465eb7a7ec9ab7883057af02/package.json#L41-L83) · [即时编辑](https://github.com/shuaiplus/inkstone/blob/f59087f66e8c524c465eb7a7ec9ab7883057af02/src/client/editor/live-preview.ts#L114-L183) · [本地队列](https://github.com/shuaiplus/inkstone/blob/f59087f66e8c524c465eb7a7ec9ab7883057af02/src/client/lib/db.ts#L238-L351) · [冲突重放](https://github.com/shuaiplus/inkstone/blob/f59087f66e8c524c465eb7a7ec9ab7883057af02/src/client/store/notes.ts#L2077-L2259) · [服务绑定](https://github.com/shuaiplus/inkstone/blob/f59087f66e8c524c465eb7a7ec9ab7883057af02/wrangler.toml#L26-L50) · [路由](https://github.com/shuaiplus/inkstone/blob/f59087f66e8c524c465eb7a7ec9ab7883057af02/src/worker/app.ts#L53-L96)

它的标签是扁平实体和多对多关联，原版 Web 客户端用完整标签名匹配。目录有独立 `parentId`，笔记有单值 `folderId`。中文检索会按 CJK 字符插入空格再建索引，只取正文前 200,000 个 UTF-16 代码单元，另有回退逻辑。客户端若直接模拟这套查询会漏掉用户期望的某些子串。[表结构](https://github.com/shuaiplus/inkstone/blob/f59087f66e8c524c465eb7a7ec9ab7883057af02/src/worker/db/schema.ts#L40-L102) · [Web 过滤](https://github.com/shuaiplus/inkstone/blob/f59087f66e8c524c465eb7a7ec9ab7883057af02/src/client/store/notes.ts#L2658-L2676) · [服务端过滤](https://github.com/shuaiplus/inkstone/blob/f59087f66e8c524c465eb7a7ec9ab7883057af02/src/worker/routes/notes.ts#L88-L96) · [分字](https://github.com/shuaiplus/inkstone/blob/f59087f66e8c524c465eb7a7ec9ab7883057af02/src/shared/markdown-utils.ts#L708-L723) · [全文索引](https://github.com/shuaiplus/inkstone/blob/f59087f66e8c524c465eb7a7ec9ab7883057af02/src/worker/db/fts.ts#L49-L70) · [查询](https://github.com/shuaiplus/inkstone/blob/f59087f66e8c524c465eb7a7ec9ab7883057af02/src/worker/routes/search.ts#L117-L160)

### 2.5　技术继承与使用边界

通过 `git ls-tree -r` 对同一路径的 Git blob 比对，排除 Windows 换行转换影响。Antheia 的 [来源说明](https://github.com/zzhlunark/antheia/blob/aa355bb38efc5c689360332edb6a7bf330aabb7a/vendor/UPSTREAM.md#L3-L33) 指向 [旧版 Winc](https://github.com/DEEIX-AI/winc/blob/d92e169e1ad59ee0512ce444d9adfd29a1ac541d/Cargo.toml#L6-L12)。另核对了旧提交的 LICENSE 和 NOTICE，两份均和 Antheia 保存的副本逐字节一致。

| Antheia 内随附的模块 | Rust 文件数 | 与旧 Winc d92e169 对应文件一致 | 与本次 Winc dev 对应文件一致 |
|---|---:|---:|---:|
| winc-core | 27 | 27 | 6 |
| winc-syntax | 24 | 24 | 0 |
| winc-emoji | 2 | 2 | 0 |
| 合计 | 53 | 53 | 6 |

三个 Cargo 清单均经过展开。53 个文件只描述这三个目录。Antheia 的编辑缓冲和应用层另有实现，布局、命中和 Markdown 部分算法由旧 Winc 移植。CPUI Render 本身又源自 Apache 时期的 Winc。两边共享技术谱系，不宜组合两套编辑器。Inkstone 与任一桌面仓库的 Rust、JS/TS、TSX、MJS、CSS 整文件同内容交集为零，未找到直接引用证据。无法据此排除局部借鉴。[引擎移植说明](https://github.com/zzhlunark/antheia/blob/aa355bb38efc5c689360332edb6a7bf330aabb7a/crates/antheia-engine/src/lib.rs#L12-L14) · [渲染层溯源](https://github.com/zzhlunark/antheia/blob/aa355bb38efc5c689360332edb6a7bf330aabb7a/vendor/cpui/NOTICE#L1-L12) · [语法层对旧 core 的使用](https://github.com/zzhlunark/antheia/blob/aa355bb38efc5c689360332edb6a7bf330aabb7a/vendor/winc-syntax/src/lib.rs#L12-L14)

| 来源 | 本次核对 | 实施限制与建议 |
|---|---|---|
| Antheia、选定旧 Winc、CPUI | Apache-2.0 | 保留许可文本、相关版权和 NOTICE、修改文件标记。自有名称、图标和品牌，核对 gemoji、Lucide、字体等各自条件。单 EXE 可在「关于」中内嵌许可并可导出。[NOTICE](https://github.com/zzhlunark/antheia/blob/aa355bb38efc5c689360332edb6a7bf330aabb7a/NOTICE#L1-L36) · [旧版声明](https://github.com/DEEIX-AI/winc/blob/d92e169e1ad59ee0512ce444d9adfd29a1ac541d/NOTICE#L1-L9) · [Apache 第 4、6 条](https://www.apache.org/licenses/LICENSE-2.0) |
| 当前 Winc | GPL-3.0-or-later | 私下研究与对外分发义务不同。如分发基于其代码的整合衍生程序，应按 GPL 条件提供对应源码、构建所需材料及相应权利。未假设用户已选择开源。主方案独立实现所借鉴的策略，禁止把新版补丁直接混进 Apache 分支。[变更声明](https://github.com/DEEIX-AI/winc/blob/74505b3f9768c1325d2309ea5597ac07cb7b75ad/NOTICE#L1-L15) · [GPL 第 2、5、6 条](https://opensource.org/license/gpl-3-0) |
| Inkstone | LGPL-3.0-only | 本方案只依据已观察的接口独立适配，首版不打包上游代码。若将来复制、修改或组合分发其实现，须单独检查 LGPL 和 GPL 所引用条款、源码和重新链接等要求。[清单](https://github.com/shuaiplus/inkstone/blob/f59087f66e8c524c465eb7a7ec9ab7883057af02/package.json#L1-L8) · [LICENSE](https://github.com/shuaiplus/inkstone/blob/f59087f66e8c524c465eb7a7ec9ab7883057af02/LICENSE#L1-L14) · [LGPL 第 4 条](https://opensource.org/license/lgpl-3-0) |
| SQLite | 上游核心为公有领域 | Rust 绑定、编译选项和额外扩展分别复核。锁文件是检查入口，最终按 Windows 实际启用的依赖和资源生成清单。[SQLite 声明](https://www.sqlite.org/copyright.html) |

这是一份工程合规清单。发布前仍须按实际取用的文件、依赖和分发方式完成逐项审计。

## 3　技术路线比较与取舍

| 路线 | 优势 | 代价 | 判断 |
|---|---|---|---|
| 复用 Antheia 编辑主链及适配版 CPUI，自建笔记外壳 | 已有可编辑排版、依赖边界清楚、可独立测引擎。许可选择余地较大 | 须解决大文档同步解析、图片内存、会话与 IME 事务 | **首选。先证实普通笔记的输入和切换性能** |
| 直接扩展完整 Antheia | 最快获得菜单、多页、历史与拖放 | 文件工作区、自动写原件、网络更新、导出和卡片等职责需要回拆 | 选择性移植文件操作和命令，避免长期维护完整 fork |
| 裁剪当前 Winc | 大文件、高级 IME、增量解析与缓存释放较强 | Markdown 与 IDE、后端和全局状态交织。授权与单文件改造成本较高 | 若真实输入瓶颈落在 Antheia 核心，且接受 GPL 分发条件，再评估 |
| 旧 Winc 全量或自行拼接两个引擎 | 可取 Apache 旧代码 | 缺少新改进，坐标、撤销、输入法与渲染要维护两个版本 | 仅使用 Antheia 已固定的旧组件 |
| 纯 Win32 + DirectWrite 自建，或嵌入 WebView2 + CodeMirror | 前者控制力强，后者 Markdown 生态成熟 | 前者要重做命中、排版、IME 和无障碍，后者需计算额外运行时、子进程和内存 | 都缺少足够的首版收益证据。大部分困难可用现有 Rust 组件解决 |

即使未来确定接受 GPL，我仍优先验证 Antheia。排序依据是日常笔记的编辑链、复用时必须承担的代码量和真实风险。不能用两个上游不同口径的跑分判定谁更快。上游变更通过固定版本、补丁清单、属性测试和基准再引入。在开放许可路线中单独追踪旧源的安全与正确性修复。

## 4　建议架构与编辑路径

### 4.1　进程和职责

```text
Windows x64 单进程
├─ CPUI 窗口与 Win32 适配   标签树、列表、标签页、快捷键、托盘、DPI、拖放
├─ 当前文档会话             Rope、撤销、IME、源码锚点、编辑/源码视图
│  └─ Antheia 组件          text → md → engine + typeset → view
├─ 笔记库                   笔记、树关系、草稿、历史、附件和备份
│  ├─ 单写入队列            保存优先，SQLite 短事务，失败可见
│  └─ 可取消后台任务        检索、解析、缩略图和导入，按预算限并发
└─ 将来可选的同步适配器     仅访问已确认版本，独立映射本地与远端
```

先用少数模块和普通线程、消息队列，不引入常驻 Web 服务、浏览器、插件框架或异步网络运行时。UI 线程负责输入、当前文档和绘制，不等待数据库扫描、附件复制和完整解析。每个后台结果携带笔记 ID、内容代次和必要的布局条件，旧结果丢弃。写入结果只确认对应代次，才能避免「刚切到 B，A 的旧保存把 B 标成已保存」。搜索不能占着写入队列，缩略图不能饿死持久化。

首轮保留 `antheia-text/md/typeset/engine/view/theme`，沿用配套的旧版 winc-syntax、winc-emoji 及所需传递依赖。复用 `antheia-io` 中编码检测与安全保存能力。应用层仅按需迁入表格、查找、剪贴板、快捷键等关联命令与测试。拆开 `antheia-media` 的本地解码与网络分支，排除自动更新、下载、印刷导出、卡片生成和无关资源。保留中文字体回退、键盘导航、IME、无障碍和错误提示。

### 4.2　编辑体验和负载分级

- **正常编辑。** Markdown 原文始终可取。标题、粗斜体、任务框、引用、代码、表格和图片直接呈现。进入编辑块显示必要标记，选择区、撤销和源码切换使用同一源区间。复杂表格或未知扩展可就地露源码，原样保留无法解释的内容。第一版不承诺与网页 HTML、Mermaid 或全部数学扩展逐像素一致。
- **小改动。** 延用 Rope 与局部解析、块复用。只让当前块、受影响邻块及可见脏区重排。测到布局遍历成本过高才引入块高前缀和或局部索引，先保留简明的顺序数组。复用键至少区分文本、宽度、字体、缩放、主题和图片尺寸。光标位置按源字节及字素边界保存，和 Windows UTF-16 接口明确换算。
- **复杂改动。** 给同步重解析设可预判的字节/块数上限以及耗时监测。跨围栏、引用定义、整段粘贴等可能触发全文时，先显示有效的局部源码，旧渲染不可用于点击或选区。后台对 Rope 快照解析，主线程只接纳相同代次。恢复排版以首个可见源位置为锚，防止跳屏。需要改造 Antheia 当前同步假设，先验证变化前后的解析结果一致。
- **大文档。** 从约 256 KiB 或高块密度开始评估耗时，约 1 MiB 密集 Markdown 优先验证快速可编辑路径。以实测复杂度、超长行和峰值决定是否进入轻量源码模式。分流要放在 `read_text` 和 `Engine::new` 之前，复用同一文本内核，只按视口测量行，跳过全量 Markdown。20 MiB 是压力样本，先争取流畅源码编辑。极端单行若不能安全展示，明确降级并保全原件，禁止截断后写回。[上游整篇读取](https://github.com/zzhlunark/antheia/blob/aa355bb38efc5c689360332edb6a7bf330aabb7a/crates/antheia-io/src/lib.rs#L148-L153) · [引擎初始化](https://github.com/zzhlunark/antheia/blob/aa355bb38efc5c689360332edb6a7bf330aabb7a/crates/antheia-engine/src/engine.rs#L72-L85)
- **多页和托盘。** 活动页保留完整编辑器，最近 1 至 2 页在总预算内保留可复用状态。其他页先释放图片和排版，预算紧时把草稿安全落盘后再卸载文本。限制全部页的撤销内存，不能简单按每页 8 MiB 相乘。恢复会话保证文本、定位与脏状态，跨重启完整撤销链暂不承诺。托盘隐藏后短暂防抖再回收派生缓存，停止光标动画和持续绘制。
- **中文输入。** 单独标识预编辑状态，区分渲染代次和已提交代次。草稿、检索、历史、标签解析只接收已提交快照。组字过程中切页、隐藏、撤销和退出要先向输入法结束组合，按真实提交事件结算，不把残留拼音写进别的页面。覆盖微软拼音、常用第三方输入法、组合字符、emoji、缩放和跨显示器候选窗。

### 4.3　本地图片与附件

1. 库内拖入或粘贴资源时，默认复制原字节到库的临时区，流式计算摘要并记录原文件名、类型和长度。写完、刷新并校验后，同卷移到不变的资源路径。正文用 `![说明](assets/<资源ID>.png)` 或 `[报告.pdf](assets/<资源ID>.pdf)`，文档虚拟根指向库根。改标题、换标签、树移动均不改链接。
2. 资源就绪后再用事务提交正文或持久草稿及引用。文件系统与 SQLite 不能共同原子提交。中途崩溃允许多一个未引用的文件，重启对账且延迟清理。回收必须检查有效版本、草稿、回收站、历史、备份中的固定引用及导入中的任务。文件缺失显示可定位的占位符，不能连带删除正文。
3. 图片只解码视口附近及小范围预取。一至两个工作线程，先读尺寸、限制像素和解码峰值，按目标大小缩放。优先复用现有 PNG/JPEG 等必要解码器。Windows WIC 可作 A/B 候选，只有编解码器支持相应变换时才按目标尺寸解码。初设全局缩略图预算 24 MiB，按字节淘汰。同一资源跨页共享，原图不长期驻留。解码超预算时保留附件和打开原图入口。[WIC 变换接口](https://learn.microsoft.com/en-us/windows/win32/api/wincodec/nn-wincodec-iwicbitmapsourcetransform)
4. 默认不请求网络地址、不自动读取 UNC 目标、不自动执行脚本或启动附件。导入时核对真实路径和重解析点，避免链接越出允许范围。未知格式只作附件。库外原件的相对链接以原文档位置解释，不擅自搬动。导入外部 Markdown 时列清将复制的资源、缺失项和无法迁移的绝对路径。

## 5　本地库、标签身份和搜索

### 5.1　为什么用 SQLite 存原文

| 方案 | 适用处 | 本项目的主要取舍 |
|---|---|---|
| 文件夹层级直接生成树 | 以资源管理器为主的笔记 | 无法自然表达同一篇笔记在多处显示、空标签和不同标签中的独立顺序，排除 |
| 平铺 Markdown 文件 + SQLite 标签库 | 需要其他编辑器随时直接改库内原件 | 可行的第二选择。外部改名、删除、重复文件、附件引用与数据库之间要对账，批量操作跨事务 |
| **SQLite 存 UTF-8 Markdown 和关系 + 文件存资源** | **几百篇、多层标签、免问退出** | **推荐。** 单事务保存正文、关联、草稿和历史。库内文档经导出后可在其他编辑器使用，需要认真做恢复和迁移 |
| 单一 JSON 或图片全塞进同一个库 | 小型交换文件，或特别重视整包复制 | 整包重写或大型对象备份、临时释放、浏览器外打开附件等成本较高 |

建议 Windows x64 MSVC 静态 CRT，SQLite 使用锁定版本随 EXE 构建，Rust 绑定可选 `rusqlite`，核对实际启用的功能和体积。搜索设计先不依赖 FTS5。即便预编译选项包含 FTS5，也不代表需要建立索引。单 EXE 表示交付一个程序文件，笔记和附件独立保存，升级只替换程序。

```text
程序目录/Notes.exe
笔记库/library.sqlite       正文、树、关系、历史、库内草稿
笔记库/assets/              不可变图片和附件
笔记库/staging/             未完成的导入
本机状态/session.sqlite     外部文档草稿、页序、定位和窗口状态
备份位置/日期-库ID/          可校验的冻结快照和对应资源
```

默认把本机状态放用户本地数据目录。显式便携模式可改放 EXE 旁的可写数据目录，避免在系统盘意外留下外部文件副本。常用本地库建议使用本地固定盘。当前项目目录在 OneDrive 下，这不意味着应该把运行中的数据库放在同步目录。向网盘复制已关闭的快照，避免两个客户端对同一活库进行文件级同步。默认不承诺静态加密，需明确外部草稿、历史和备份也可能包含敏感原文。

### 5.2　小而完整的数据模型

| 实体 | 关键内容与约束 |
|---|---|
| 笔记 | 稳定 ID、标题、Markdown 原文、内容版本、更新时间、删除时间。标题允许同名，和文件名独立。大字段不进入树和首页查询。 |
| 标签节点 | 稳定 ID、父 ID、显示片段、规范化比较键、顺序、颜色。根用固定内部根节点。父 ID 与比较键唯一。完整路径由父链生成，改名不改 ID。 |
| 直接关联 | 笔记 ID + 标签 ID 唯一，附直接挂载顺序和来源。父级汇总临时计算，不写冗余祖先关联。对标签 ID 建反向索引。 |
| 草稿与版本 | 草稿保存基准版本、编辑代次和可恢复原文，区分正式版、脏稿、回收站和历史。草稿的标签增删随草稿恢复或放弃，提交时校验基版。 |
| 资源及引用 | 资源 ID、校验值、大小、类型、原名、相对位置。引用覆盖各个有效版本。附件与笔记多对多。 |
| 会话 | 库 ID + 笔记 ID，或外部文件标识 + 路径及上次磁盘指纹。按恢复批次记录页序、活动项、光标、滚动和草稿引用。会话丢失也能单独枚举库内及外部孤立草稿。 |

**标签关系的维护规则。** 本地树操作直接维护节点和显式关联，普通拖拽不改正文。路径以半角 `/` 分段，节点片段禁空、前后空白、分隔符及控制字符，比较键按 NFKC 和大小写规则统一，原始显示名保留。导入已有 `tags` / `tag` 和正文 `#工作/项目` 时记录来自文本的关联。每个标签可同时有「界面设置」与「文本提取」两个来源，展示只计一次。用户若尝试解除仍由正文声明的关联，展示匹配处并提供同步修改原文的预览，取消则不产生假删除。

- 显式关联只存 ID。移动纯界面分支仅改父节点和排序，计算受影响的导出路径。若正文原来就写了旧路径，先预览需改动的 YAML 值及行内标记，精确修改合法语法片段，跳过代码、URL 和注释。含歧义、脏草稿或解析失败时不静默替换，先解决冲突或取消。将要改写的正文与关联一起校验基版和提交，保留可逆快照。
- 导出及将来同步在**副本**里把尚未由文本表达的显式关联合入标准 YAML `tags`，已有合法字段和其他元数据尽量保留，不重复写父级。未识别 YAML 避免重序列化，给出冲突清单和无损原文。自有整库导出附带清单，记录显式关系、文本来源和原始身份。回读自己的投影按清单或同步基线识别生成项，不能把每次导出的标签再当作新来源。
- 对几百篇笔记，加载标签、标题及直接关联即可。按标签维护轻量集合，展开时递归合并后代，按笔记 ID 去重。若用稠密序号做位集合，500 篇每标签理论净位图为 64 字节，200 个约 12.5 KiB，未含对象和映射。普通集合足够时先用普通集合。移动前检查祖先链，异常导入的失父或循环节点进入待修复区。
- 同一个库只有一个写入者。优先验证短事务、外键约束、回滚日志和 `synchronous=FULL`。长搜索拆批释放读事务。若写入等待成为瓶颈，再以相同故障测试对照 WAL + FULL、检查点及其额外文件。不能为缩小目录而关闭日志或只复制运行中的主库。[事务机制](https://www.sqlite.org/atomiccommit.html) · [同步级别](https://www.sqlite.org/pragma.html#pragma_synchronous) · [WAL 约束](https://www.sqlite.org/wal.html)

### 5.3　保存、恢复与可迁移性

- 草稿在已提交输入暂停约 0.5–1 秒后写入。持续输入每约 2 秒触发一次，切换、隐藏、退出时立即刷新。UI 区分「已修改、已写草稿、已保存、写入失败」。只有持久化成功才能标记完成，未写入的短时间窗口仍可能因断电丢失。退出应用时先持久化库内及外部草稿，再发布引用完整的新会话。保留前一次可用会话，恢复时检查孤立草稿。
- 外部文件只在明确保存时写回，优先保留编码、BOM、换行与原路径。核对基线和文件身份，同目录临时写入、刷新、复核、替换，失败保留原件。发现并发改动保留两版，提供比较或另存。读取与替换间仍有竞态，必须做外部应用同时保存的故障测试。[上游 I/O](https://github.com/zzhlunark/antheia/blob/aa355bb38efc5c689360332edb6a7bf330aabb7a/crates/antheia-io/src/write.rs#L157-L228) · [Windows 文件替换](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-replacefilew)
- **备份**用 SQLite 在线备份 API 生成一致快照，从快照列出资源，禁止清理任务在复制期间移除它们。校验 `integrity_check`、外键、笔记数、关联数、草稿、资源字节及摘要，写完清单才发布完整备份。恢复到新目录并验证，再切换。迁移前保留可用旧快照。默认库备份不混入其他外部文件的本机草稿，用户可单独导出会话。[SQLite Backup API](https://www.sqlite.org/backup.html) · [Rust 绑定](https://docs.rs/rusqlite/latest/rusqlite/backup/index.html)
- **迁移**支持一键导出「每篇一个 UTF-8 .md + assets + 清单」，同名标题带短 ID，清理 Windows 保留名与末尾空格。按标签列多个索引链接也只生成一份正文。默认导出用户当前看到的最新内容并标注草稿状态，可选只导正式版。通用 Markdown 保留正文和标签路径，空节点、颜色、排序和历史只有整库备份能完整保证。交付验收需把导出导入新库并逐篇比对。

### 5.4　中文检索先做精确子串

标题和标签驻留，输入即筛。全文默认按当前筛选范围，在后台短批量读取最新有效正文，用 UTF-8 字节子串匹配，Rust 可复用 [memchr Finder](https://docs.rs/memchr/latest/memchr/memmem/struct.Finder.html)。标题命中先呈现，正文结果分批到达。取消旧查询，按笔记和代次去重。当前未写盘编辑覆盖旧正文，未提交 IME 不入结果。代码、标点、单字与双字可检索。匹配全文和用户期望的大小写/规范化选项分别测试，不能把字节位置当显示字符序号。

几百篇通常先受**总文本字节量**支配。第 7 节数据支持先扫描约 16 MB 库，较大库要设升级条件。若实测连续两轮超预算，再比较只读连接受限映射与可重建的 FTS5 中文分字短语索引。映射可能抬高工作集。索引只生成候选，原文复核，特殊符号、未索引尾段、索引落后与草稿必须补查。禁止为了命中率从 UI 线程反复打开几百个文件。[SQLite 子串语义](https://www.sqlite.org/lang_corefunc.html#instr) · [FTS5 与 trigram 限制](https://www.sqlite.org/fts5.html#the_trigram_tokenizer)

## 6　未来接入原版 Inkstone

**普通笔记、完整路径标签、可选目录及资源可以沿用原版接口。父级汇总和整支移动由 Windows 客户端负责，原版网页仍按完整标签名查询。** 若要求所有客户端都原子地移动整棵子树、共享手动顺序或保留超限路径，就超出了已见到的契约。优先让 Windows 提供这些本地能力，避免修改服务端。

### 6.1　把层级映射成完整标签名

| 本地概念 | 原版承载方式 | 关键注意点 |
|---|---|---|
| 工作 → 工厂 → 产线 | Markdown 的 `tags: [工作/工厂/产线]` 或 `#工作/工厂/产线` | 上游确实接受半角斜杠。只传直接挂载的完整路径，不额外给每篇笔记加全部祖先。Windows 收到后按段补出虚拟父级。 |
| 笔记有多个归属 | 一篇正文中多个标签 | 同一笔记只同步一次，不能按分支生成副本。多个同名末级按完整路径区分。 |
| 空分支 | 可以显式创建同名完整路径的手工标签 | 本机验证一个零关联标签随全量返回。自动推导的空祖先、展开状态和同级手动排序不能假定可还原，保留本地元数据。 |
| 原版文件夹 | 单独保存其 ID、父级和笔记的单值 folderId | 不把第一个 Tag 偷换成文件夹。导入时保留原目录关系，可另显「远端目录」筛选。新笔记默认无目录，可选择目标目录。目录移动用 parentId/beforeId，禁止随标签拖动误删远端目录。 |
| 版本及顺序 | 本地稳定 ID + 远端映射 + rev | 远端标签改名可换 ID 或合并，名称并非永久主键。笔记摘要虽有 position，普通创建/更新请求没有自由排序字段。本地每标签排序保留在本机。 |

**源码依据。** 标签表只有 name 等字段，没有父 ID。正文提取先看 YAML `tags` 或 `tag`，再识别内联标签，跳过受保护的代码、网址等区域，按 NFKC 和小写去重，最多 64 个。只含 ASCII 数字的项会被忽略。手工标签写入禁止空白及 `#`。全文标签路径上限为 **60 个 UTF-16 代码单元，包含所有斜杠**，按整条路径计算。文件夹 12 层上限不约束本地标签树。[提取语法](https://github.com/shuaiplus/inkstone/blob/f59087f66e8c524c465eb7a7ec9ab7883057af02/src/shared/markdown-utils.ts#L162-L179) · [合并与规范化](https://github.com/shuaiplus/inkstone/blob/f59087f66e8c524c465eb7a7ec9ab7883057af02/src/shared/markdown-utils.ts#L365-L416) · [手工标签](https://github.com/shuaiplus/inkstone/blob/f59087f66e8c524c465eb7a7ec9ab7883057af02/src/worker/routes/tags.ts#L35-L79) · [文件夹接口](https://github.com/shuaiplus/inkstone/blob/f59087f66e8c524c465eb7a7ec9ab7883057af02/src/client/lib/api.ts#L361-L383) · [笔记字段](https://github.com/shuaiplus/inkstone/blob/f59087f66e8c524c465eb7a7ec9ab7883057af02/src/shared/types.ts#L255-L274)

**边界。** 本地新标签建议提示远端兼容状态，超长或含歧义的标签仍可本地用。旧库里的 `A//B`、末尾斜杠、全角斜杠、同父大小写冲突先保留原样并提示映射，不静默拆分或合并。原版逐字改名、客户端规范化和 SQL 比较不完全同义。超过数量、长度或名称限制时显示具体待处理项，不截断后标为同步成功。

**整支同步。** 在本地先固定标签 ID 与受影响笔记清单、旧路径和新路径。预检远端同名合并和本地脏稿。优先按每篇笔记的最新基版一次改完涉及的所有完整路径，通过带 rev 的 PATCH 提交，成功一篇记录一篇，再处理显式空标签及无引用旧手工标签。失败可继续，保留旧标签直到确认无引用。原版单个标签改名也可作为单标签优化，但会改正文和版本，必须重新拉取，不能再盲目逐篇重放。原版没有整支事务，其他客户端可能看到中间态。[按原名精确改写](https://github.com/shuaiplus/inkstone/blob/f59087f66e8c524c465eb7a7ec9ab7883057af02/src/shared/markdown-utils.ts#L518-L550) · [新 ID 与合并](https://github.com/shuaiplus/inkstone/blob/f59087f66e8c524c465eb7a7ec9ab7883057af02/src/worker/routes/tags.ts#L112-L204) · [改写相关笔记](https://github.com/shuaiplus/inkstone/blob/f59087f66e8c524c465eb7a7ec9ab7883057af02/src/worker/routes/tags.ts#L301-L418)

### 6.2　接口与恢复顺序

1. **建立身份。** 用户主动启用后再引入网络模块。确认可信站点和 HTTPS，按原站 `/api/auth/login` 流程处理会话及可选二次验证，写请求带 `X-Inkstone-Client: 1`，来源标志 `X-Inkstone-Origin` 仅用于识别客户端。凭据使用 Windows 安全存储，分站点、账号和库隔离。登录后查看 `/api/health` 的附件后端和实时能力。[认证与 Cookie](https://github.com/shuaiplus/inkstone/blob/f59087f66e8c524c465eb7a7ec9ab7883057af02/src/worker/middleware/auth.ts#L51-L135) · [客户端登录](https://github.com/shuaiplus/inkstone/blob/f59087f66e8c524c465eb7a7ec9ab7883057af02/src/client/lib/api.ts#L278-L301) · [能力查询](https://github.com/shuaiplus/inkstone/blob/f59087f66e8c524c465eb7a7ec9ab7883057af02/src/worker/app.ts#L67-L92)
2. **全量。** `GET /api/sync?since=0` 返回按 ID 排列的摘要，每页最多 500 篇。记录第一页 cursor 为 C，下一页用 `since=0&after=<nextKey>&snapshot=C`。目录和标签只取第一页，不能用后页的空数组清空。C 是追赶变更用的序号，不能当成所有查询在同一时刻的数据库快照。正文另取 `GET /api/notes/:id`，校验详情实际 rev。只拿到摘要时不能把本地正文版本提前标成最新。[服务端分页](https://github.com/shuaiplus/inkstone/blob/f59087f66e8c524c465eb7a7ec9ab7883057af02/src/worker/routes/sync.ts#L206-L256) · [客户端追赶](https://github.com/shuaiplus/inkstone/blob/f59087f66e8c524c465eb7a7ec9ab7883057af02/src/client/store/notes.ts#L254-L312) · [正文版本测试](https://github.com/shuaiplus/inkstone/blob/f59087f66e8c524c465eb7a7ec9ab7883057af02/src/client/store/notes.test.ts#L48-L61)
3. **增量。** 从 C 拉取至 `hasMore=false`。一次最多读取 500 行变更，再按实体归并，数量不一定等于 500 篇。增量的 `facetsFull=true` 时整体替换标签和目录，否则合并差量与删除项。每页数据和游标同事务落盘，待取正文有持久任务。序号不要求连续，过旧则全量重扫。周期清理以保留约 5,000 条变更为目标。服务恢复旧备份时提供显式重校准。WebSocket 仅作提醒，首个适配版可只做 HTTP 拉取。[游标计算](https://github.com/shuaiplus/inkstone/blob/f59087f66e8c524c465eb7a7ec9ab7883057af02/src/worker/routes/sync.ts#L24-L111) · [响应与 WS](https://github.com/shuaiplus/inkstone/blob/f59087f66e8c524c465eb7a7ec9ab7883057af02/src/worker/routes/sync.ts#L158-L204) · [清理](https://github.com/shuaiplus/inkstone/blob/f59087f66e8c524c465eb7a7ec9ab7883057af02/src/worker/backup/scheduler.ts#L138-L151) · [客户端](https://github.com/shuaiplus/inkstone/blob/f59087f66e8c524c465eb7a7ec9ab7883057af02/src/client/lib/sync.ts#L188-L219)
4. **更新与冲突。** 本地可采用符合其字母表的 26 位小写 ULID，保留本地 ID 与远端 ID 非一一对应的能力。相同 ID 的 POST 可能返回已有笔记，要核对内容。PATCH 带基版 rev，出现 409 读取 `error.details.server`，保留本地冲突副本或人工合并。标题改动还可能改写其他笔记的 Wiki 链接。DELETE 是软删，变更可能为带 deletedAt 的 upsert。彻底清除才是删除事件。DELETE 没有调用方预期 rev，离线删除必须先拉取复核，有冲突就停，无法消除最后的竞争窗口。[ID](https://github.com/shuaiplus/inkstone/blob/f59087f66e8c524c465eb7a7ec9ab7883057af02/src/worker/lib/id.ts#L4-L47) · [创建](https://github.com/shuaiplus/inkstone/blob/f59087f66e8c524c465eb7a7ec9ab7883057af02/src/worker/routes/notes.ts#L252-L305) · [版本检查](https://github.com/shuaiplus/inkstone/blob/f59087f66e8c524c465eb7a7ec9ab7883057af02/src/worker/routes/notes.ts#L343-L369) · [更新与软删](https://github.com/shuaiplus/inkstone/blob/f59087f66e8c524c465eb7a7ec9ab7883057af02/src/worker/routes/notes.ts#L511-L618) · [清除](https://github.com/shuaiplus/inkstone/blob/f59087f66e8c524c465eb7a7ec9ab7883057af02/src/worker/routes/notes.ts#L669-L741)
5. **附件。** `POST /api/files` 用 multipart 的 `file`，可选 `noteId` 必须指向已有且未删除的笔记。新文档可不带 noteId 上传，保存资源映射后，只在同步副本将链接改为 `/api/files/<远端ID>`，下载时反向转换。附件不在普通变更实体中，按正文引用及文件列表核对。服务端生成 ID，断线重试前先查已有上传，不能盲重传或清理历史仍引用的资源。优先 R2，其次 KV，无后端时保留本地。[上传路由](https://github.com/shuaiplus/inkstone/blob/f59087f66e8c524c465eb7a7ec9ab7883057af02/src/worker/routes/files.ts#L116-L181) · [存储选择](https://github.com/shuaiplus/inkstone/blob/f59087f66e8c524c465eb7a7ec9ab7883057af02/src/worker/attachments/backend.ts#L19-L23) · [变更类型](https://github.com/shuaiplus/inkstone/blob/f59087f66e8c524c465eb7a7ec9ab7883057af02/src/worker/db/writes.ts#L1-L8) · [历史引用](https://github.com/shuaiplus/inkstone/blob/f59087f66e8c524c465eb7a7ec9ab7883057af02/src/worker/attachments/references.ts#L13-L30)
6. **容量预检。** 当前正文上限 1,900,000 UTF-8 字节，标题 512 个 UTF-16 单元，远端目录名 120、深度 12。单附件 25 MiB、用户配额 1 GiB、每小时 100 次上传尝试。以转换完标签和资源链接的副本验算，保留超限本地原文。上线前按目标站点版本重新做契约测试。[限制集中定义](https://github.com/shuaiplus/inkstone/blob/f59087f66e8c524c465eb7a7ec9ab7883057af02/src/shared/constants.ts#L16-L39) · [截断与编码](https://github.com/shuaiplus/inkstone/blob/f59087f66e8c524c465eb7a7ec9ab7883057af02/src/shared/text-utils.ts#L1-L34)

第一版仅预留稳定 ID、内容版本、删除时间、资源引用、可迁移的 schema 和导出边界。连接已存在的远端库时先做首次对账预览，不因标题相同自动覆盖。远端映射、基版、游标和待发队列到同步阶段再建。同步不能替代历史备份。

### 6.3　本机验证记录

使用固定的 Inkstone 源码和锁文件，Node 24.15.0、Wrangler 4.120.0，Vitest 4.1.10。系统 Node 24.14.0 低于清单要求，实际运行测试时改用校验过的临时匹配版本。依赖安装关闭生命周期脚本。Worker 使用独立配置副本，去掉 Workers AI，使用原 Worker 入口和项目的 TypeScript 路径别名，仅监听本机回环，D1、R2、KV、Durable Objects 均为本地模拟。没有接入真实账户、修改线上配置或构建前端。[Cloudflare 本地开发边界](https://developers.cloudflare.com/workers/local-development/)

| 原版测试或请求 | 本次观察 |
|---|---|
| 项目自带 Vitest | 30 个测试文件，183 项通过。没有据此宣称完整线上端到端验收。 |
| 在一篇笔记中混用 YAML、重复内联标签和行内代码 | 得到「工作/工厂/产线、工作/工厂/设备、待办」三个唯一标签，代码中的标记被忽略。按两条叶子或待办各查得 1 篇，按工作或工作/工厂各 0 篇。 |
| 手工创建空标签，改名叶子、再改单独建立的父标签 | 空标签随全量返回。叶子改名重写 1 篇，rev 从 1 到 2、标签 ID 改变。父标签改名重写 0 篇，子路径没跟着改，笔记仍为 rev 2。 |
| 继续用旧 rev 修改同一篇 | 返回 409，错误详情有服务端 rev 2。验证的是过期版本拒写，没有模拟两个真实设备同时操作。 |
| 初始 2 篇欢迎文 + 1 篇测试 + 导入 498 篇 | 全量为 500 + 1，501 个不同 ID，第一页没有 content 字段。第二页标签数组为空但 facetsFull 仍为 true。翻页间改第一页的笔记，再从首游标拉到 1 个增量，版本与写入一致。 |
| 普通 Markdown 附件和 PNG 上传、下载 | 两次文件哈希均一致。单独上传第一份文件后同步游标未变。只验证了本地 R2，不代表真实 R2、KV 或跨设备网络表现。 |

首轮使用 PowerShell 表单上传和批量导入均返回 400，导入提示表单无效。换全新临时数据目录和标准 multipart 客户端后，上传 201、导入 200，复测成功。没有修改 Worker 业务代码，未定位第一个客户端失败的更细原因。

## 7　实测、优化和拟议预算

### 7.1　Windows 原版实测

机器为 Windows 11 专业版 x64，系统版本 10.0.26300，i5-11300H，8 个逻辑处理器，约 16 GB 内存。使用官方发布文件并核对 GitHub Release API 公布的 SHA-256。两份样本都使用独立临时配置及合成文件，禁用自动更新。未编译 Rust 开发分支。本机测试有其他后台活动，第三轮部分样本与依赖安装重叠，保留所有离群值。下列数字是路线筛选资料，不能外推到用户未来的每台电脑。

| 发布物 | 实际字节 | 折算 | 单文件判断 |
|---|---:|---:|---|
| [Antheia v0.3.1](https://github.com/zzhlunark/antheia/releases/tag/v0.3.1) 独立 antheia-md.exe | 17,039,360 | 16.25 MiB | 可独立取得 EXE，本机运行了离屏入口 |
| [Winc v0.4.0](https://github.com/DEEIX-AI/winc/releases/tag/v0.4.0) x64 便携包内 winc.exe | 24,241,664 | 23.12 MiB | 包内另有 winc-pty.exe、OpenConsole.exe、conpty.dll 和 Linux 服务端等，不能把主 EXE 当完整分发体积 |
| Winc 同一便携 ZIP | 15,005,172 | 14.31 MiB | 这是压缩包，不能与裸 EXE 横比 |

Antheia 裸 EXE 的 SHA-256 为 `f310834b2e8fdf70a4fcd436ebfb2e87c476ef2cabd0e0f2f02fcae198c5306f`，Winc ZIP 为 `04b994681547079e4b1af0cb527ea6e828e75900c58a777a395e724e471e2ada`。

**输入样本。** UTF-8、LF、无 BOM，以如下块连同末尾空行重复至不超过 32、256、1024 KiB，共 32,670、261,954、1,048,410 字节。等长编号版把每块的 2026 换为从 1 开始的四位编号，A-17 换为编号加 1357 的四位数字，资料换为六位编号。不同块会暴露相同段落反复命中缓存所掩盖的成本。没有图片或真实用户内容。

```markdown
## 项目计划 Plan 2026

今天讨论了**高性能树状笔记软件**，记录 Markdown、中文检索、附件和进度。 [资料](guide.md)

- [ ] 回顾上月数据
- [x] 核对设备 A-17

```

**Winc 的测点。** 使用其 `WINC_BENCH` 环境变量，分别运行 `startup`、`live-typing`、`preview` 和 `idle`。live-typing 进入可编辑预览，每轮 300 帧，按内部命令插入 x 和换行，排除首次整篇排版。日志字段即使测输入也叫 scroll_frames。下表是三轮各自 P95 和最大值，单位 ms。内存为进程私有提交量观测最大值的三轮中位数，非空闲常驻。[测量入口](https://github.com/DEEIX-AI/winc/blob/4b1a55ec1aafa154ffecc3122385d368af5623c8/crates/winc-app/src/bench.rs#L154-L201) · [计时及分位](https://github.com/DEEIX-AI/winc/blob/4b1a55ec1aafa154ffecc3122385d368af5623c8/crates/winc-app/src/bench.rs#L258-L307) · [模拟按键](https://github.com/DEEIX-AI/winc/blob/4b1a55ec1aafa154ffecc3122385d368af5623c8/crates/winc-app/src/app/lifecycle/window.rs#L764-L777)

| 样本 | 每轮输入 P95 | 三轮的最大单帧 | 私有提交量 MiB |
|---|---|---:|---:|
| 32 KiB 重复 | 8.55 / 8.00 / 7.60 | 73.88 | 26.0 |
| 256 KiB 重复 | 11.02 / 8.56 / 33.88 | 104.40 | 31.1 |
| 1 MiB 重复 | 14.60 / 12.39 / 36.45 | 441.97 | 50.1 |
| 32 KiB 编号 | 9.69 / 7.65 / 47.94 | 547.81 | 28.3 |
| 1 MiB 编号 | 14.34 / 19.38 / 23.24 | 575.14 | 69.7 |

32 KiB 重复样本，三次 startup 从程序入口到上游首帧标记分别约 144.5 / 139.5 / 244.6 ms。外层 PowerShell 发起到标记分别约 534.6 / 180.1 / 681.3 ms，包含启动器和系统调度差异。没有清文件缓存或控制杀毒软件。另各跑一次预览滚动，32 KiB 与 1 MiB 重复样本的帧 P95 为 6.78 与 20.14 ms。idle 模式各观察约 4.5 秒后由测量端结束，本次两项退出码 -1 为计划内停止。私有提交量采样峰值 20.9、22.1 MiB，不能当作实际托盘或长期稳态。

**Antheia 的测点。** 用上游 `--shot 输出.png 文件.md --wheel=N`，默认 1200×800、比例 1，已查看截图并确认打开了合成中文样本。首帧计时在创建 Workbench、载入文件和创建离屏目标之后开始，不含真实窗口启动。截图保存和滚轮不在首帧计时内。重复版取 20 格，编号版取 0 格，各三轮。进程内存包含相应不同的运行过程。[离屏创建与计时](https://github.com/zzhlunark/antheia/blob/f3422f1b8972604d10514ea7f1596b6f3a447c0c/crates/antheia-app/src/shell/shot.rs#L10-L33) · [帧比对](https://github.com/zzhlunark/antheia/blob/f3422f1b8972604d10514ea7f1596b6f3a447c0c/crates/antheia-app/src/shell/shot.rs#L96-L127)

| 样本 | 三轮离屏首帧 ms | 首帧中位数 ms | 私有提交量峰值中位数 MiB |
|---|---|---:|---:|
| 32 KiB 重复 | 136.3 / 21.0 / 46.9 | 46.9 | 11.9 |
| 256 KiB 重复 | 44.5 / 55.8 / 100.9 | 55.8 | 21.8 |
| 1 MiB 重复 | 479.1 / 202.7 / 231.5 | 231.5 | 58.9 |
| 32 KiB 编号 | 41.2 / 36.8 / 46.8 | 41.2 | 13.3 |
| 1 MiB 编号 | 615.8 / 666.3 / 520.4 | 615.8 | 89.7 |

补跑同样 20 格的 1 MiB 编号版，首帧 480.9 ms，最慢帧 267.7 ms，私有提交量采样峰值 89.8 MiB。重复版 20 格三轮最慢帧为 42.6 / 83.8 / 85.8 ms。上游增量画面与强制重绘之间多次报告 65–66 个不同像素，32 KiB 对照 0/1/5 格得到 0/65/0，1 MiB 编号样本即使 0 格也出现 66。可能涉及光标或动画，不能认定为滚动错误。P0 要冻结时钟、动画、光标与输入状态后再比对，并标记差异区域。离屏首轮预检的 8 秒超时曾被终止，放宽运行等待后重试成功。正式表未删除慢样本。

**解释。** [47 次正式运行](./Windows-原版实测.csv)均核对输入文件前后哈希。进程约每 25 ms 轮询，采样可遗漏瞬时峰值。CSV 分开记录 PrivateMemorySize64 和观测到的 PeakWorkingSet64。前者是私有提交量，后者含驻留共享页。不能把二者相加，也不能用工作集缩小冒充释放提交量。[Windows 内存计数](https://learn.microsoft.com/en-us/windows/win32/api/psapi/ns-psapi-process_memory_counters_ex)

两套入口一个测内部按键，一个测离屏首帧，不能据此宣布编辑速度排名。基于这些结果，建议只为活动页保留完整排版，在 P0 加入等长不同内容的对照，同时记录慢帧、跨页切换和真实中文组字。附件中的 Linux RSS、模拟排版和打开耗时没有在本机复现，不纳入预算基线。

### 7.2　500 篇文档的检索实验

Windows 本机 Python 3.14.3 标准库，SQLite 3.50.4。对「高性能树状笔记软件」运行 FTS5 带引号查询，精确子串用作期望值。分字实验将文档和查询的每个汉字用空格分隔。

| 查询 | unicode61 默认 | trigram | 分字短语 | 期望 |
|---|---:|---:|---:|---:|
| 笔 | 0 | 0 | 1 | 1 |
| 笔记 | 0 | 0 | 1 | 1 |
| 树状笔记 | 0 | 1 | 1 | 1 |
| 状记 | 0 | 0 | 0 | 0 |

建立两个临时库，正文为上述 32 KiB 样本的 1 倍或 4 倍，加文档序号。序号从 0 到 499，每 20 篇在末尾加「独有尾词」。页缓存目标 2 MiB，回滚日志 + FULL。各路径先预热 3 次再计 20 次，P95 取排序第 19 个。每轮断言「笔记」命中 500、「独有尾词」25、「完全缺失」0。下表为 ms，统计匹配篇数，不含 UI、片段提取及排序。

| 方法 | 16,336,690 字节，尾词 P50/P95 | 同库无匹配 P95 | 65,341,690 字节，尾词 P50/P95 | 同库无匹配 P95 |
|---|---:|---:|---:|---:|
| SQLite 文本 instr | 30.18 / 39.07 | 38.41 | 200.28 / 263.95 | 218.40 |
| 逐行以 BLOB 读入 Python 做字节查找 | 20.41 / 23.24 | 27.61 | 132.71 / 176.79 | 161.34 |
| 只读连接允许映射 128 MiB，仍逐行查找 | 10.31 / 11.23 | 11.75 | 35.40 / 39.17 | 39.88 |
| 预存全部正文的 Python bytes 对照 | 5.68 / 6.77 | 7.34 | 27.51 / 34.44 | 23.58 |

映射窗口上限仅代表允许映射的范围。此次没有测映射后的工作集压力，不能直接设为默认。全内存对照还要为原文和对象额外付费。首版先让 Rust 借用逐行字节、复用匹配器并限制批次，用同数据复测，再按预算决定映射或索引。额外用 SQLite Backup API 复制小库，完整性检查为 ok，500 篇逐篇摘要比对一致。这个实验只验证正文库，未验证未来成品的资源、会话和断电恢复。

### 7.3　目标和验收口径

**以下均为待验证目标。** 基线为相近 CPU、16 GB、SSD、Windows 11 x64、60 Hz、1920×1080、100% 和 150% DPI。常规库取 500 篇、约 16 MB 正文、200 个标签节点、每篇 1–5 个关联。压力库取约 65 MB 正文。先测无图，再测图片和附件。为图片预留独立预算，不能把它们排除在产品验收之外。

| 指标 | 首版目标 | 进取目标或检查条件 |
|---|---|---|
| Windows x64 主 EXE | ≤ 16 MiB | 争取 ≤ 13 MiB。无随附运行时或下载要求，干净机器离线启动 |
| 暖启动到活动页可以输入 | P95 ≤ 250 ms | 争取 180 ms，30 次以上，记录至输入回显 |
| 冷启动 | P95 ≤ 900 ms | 争取 600 ms，20 次独立冷环境，首次安全检查另列 |
| 空闲、编辑、托盘 | 私有提交量分别 ≤ 40 / 60 / 25 MiB | 32 KiB 普通笔记，稳定 30 秒，托盘 60 秒，同时报告工作集、峰值及后台 CPU |
| 输入与滚动 | 输入消息到可见帧 P95 ≤ 20 ms、P99 ≤ 40 ms。滚动帧 P95 ≤ 16.7 ms | 目标输入 P95 ≤ 16 ms。出现 >100 ms 应用阻塞逐次定位，不能被平均值掩盖 |
| 树、切页、恢复 | 树选择到列表 P95 ≤ 25 ms，热切页 ≤ 50 ms，常规未缓存页 ≤ 120 ms | 10 个打开页按需恢复，连切 100 次后无持续线性增长，私有提交量回落至 80 MiB 内 |
| 全文检索 | 普通库完成 P95 ≤ 80 ms，压力库 ≤ 200 ms | 含无命中、短汉字、正文尾部和草稿，另测输入防抖，检索时仍满足输入预算 |
| 复杂文档 | 1 MiB 编号样本首次可编辑 ≤ 300 ms，允许先显示源码 | 目标 ≤ 1 秒完成常规富排版，复杂结构按预算降级。20 MiB 多行源码争取 ≤ 1 秒可编辑 |
| 图片与附件 | 常规混合库编辑稳态 ≤ 96 MiB，测试峰值 ≤ 160 MiB | 同页 20 张 4K JPEG、长截图、PNG、多个普通附件。视口外不批量解码，失败保留原件 |
| 数据安全 | 已确认保存的正文和附件零静默丢失，正常退出恢复所有草稿 | 模拟进程崩溃、磁盘满、锁冲突、损坏图片和备份恢复。有未解释丢失即停止发布 |

计时从接到输入到帧呈现，实测用应用事件与 Windows 帧跟踪交叉核对，必要时高速录像。IME 另测按键、候选窗、上屏和撤销。每组至少 1,000 个输入、300 帧滚动、100 次切换和 100 次查询，列出 P50、P95、P99、最大值和失败记录。冷、暖、含图片及不同 DPI 分开。构建从 opt-level 2/3、LTO、单代码生成单元、strip、静态 CRT 开始做等价 A/B。只对低频依赖尝试 s/z。保留恢复与错误处理，不默认启用全局体积优先或可执行文件压缩。[Winc 编译策略](https://github.com/DEEIX-AI/winc/blob/74505b3f9768c1325d2309ea5597ac07cb7b75ad/Cargo.toml#L130-L175) · [Antheia 编译策略](https://github.com/zzhlunark/antheia/blob/aa355bb38efc5c689360332edb6a7bf330aabb7a/Cargo.toml#L66-L82) · [Cargo Profiles](https://doc.rust-lang.org/cargo/reference/profiles.html)

## 8　主要风险及停止条件

| 风险 | 处理与通过条件 |
|---|---|
| 同步解析拖慢按键、大量不同块占内存 | 先比较普通、编号、长表、超长行和代码围栏。若限窗与视口排版后普通笔记仍频繁跨预算，定位引擎核心瓶颈，再决定是否转 Winc |
| 中文组字落盘、切页串文或光标错位 | 组字停顿超过 3 秒、换页、进托盘、退出、跨屏、撤销。任何错写或重开后内容不一致都阻止发布 |
| Tag 移动或合并导致误删除 | 检查循环、重名、旧路径文本、待保存草稿和各分支去重，验证失败回滚和整支撤销 |
| 文件、数据库和会话不同步 | 在暂存、发布资源、提交、更新会话各点强制终止，恢复后核对内容及引用，不能出现已提交正文指向半个附件 |
| 多实例、便携盘被拔、外部覆盖冲突 | 每库单写，基版校验，保留冲突副本。失败时不能误报「已保存」 |
| 兼容性或许可漂移 | 固定来源、隔离本地补丁，逐项复核品牌和第三方许可。按真实部署版本重跑契约，网页层级语义和云端整支原子性不作承诺 |

## 9　开发阶段与最终决策

| 阶段 | 交付内容 | 结束条件 |
|---|---|---|
| 本阶段 · 研究 | 源码、许可和关系核查，原版及 SQLite 实验，架构与预算 | 已形成评审稿。等待用户确认后方可开始 P0 |
| P0 · 底座验证 | 单一 Antheia 路线，固定补丁 CPUI、离线编辑链、最小真实标签切换、SQLite、图片样本、IME 和草稿试验 | 在同一 Windows 条件下测输入、切换、体积、内存和慢帧。若重写范围接近整套引擎，或关键指标无法达标，先给出证据和替代方案，不并行维护两套产品 |
| P1 · 可日用闭环 | 多层树、多归属、默认单页、右键新页、外部文件、托盘、退出恢复、草稿和安全保存 | 通过第 1 节行为矩阵，重点测试多页脏稿、重开和不可写场景 |
| P2 · 资料管理 | 图片附件、标签批量操作、全文检索、回收站、历史、Markdown 往返及整库备份 | 两档 500 篇库正确且响应达标，能恢复到全新目录 |
| P3 · 便携交付 | 构建精简、禁网验收、长期运行、Windows 干净环境、升级回滚与许可清单 | 单文件程序、无账户、网络断开可用，完成异常与性能验收 |
| 后续单独启用 | Inkstone 映射与同步，先只读拉取，再可回滚双向写入 | 独立测试站验证分页、并发、改名、离线删除、配额、目录保留和资源恢复后，才考虑连接真实数据 |

**最终建议。** 以 Antheia 的编辑组件作为第一候选，围绕稳定笔记 ID 和多层 Tag 关系开发 Windows 应用。只实现一套文本模型，优先证明在普通中文笔记里输入、切换和恢复都可靠。大文档性能靠真实轻量路径和缓存预算，未来同步靠可转换的数据边界。首版交付范围不含在线服务。

**需要确认的产品取舍。** 默认父标签包含后代，拖动笔记默认增加归属。库内原文存 SQLite，允许整库导出为 Markdown。外部 Markdown 可直接打开。退出保留草稿，单关脏页可选保存或丢弃。确认这些方向后再启动 P0。
