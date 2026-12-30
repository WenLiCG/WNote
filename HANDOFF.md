# Windows 树状笔记软件交接

## 当前进展 · 2026-12-30 · 0.2.0

用户要求尽量沿用 Winc 的视觉与交互，保留 Antheia Markdown 编辑器和自研多层 Tag，并让以后跟随 Winc 编译尽量简单。范围仍为本地 Windows 笔记，分类不依赖物理目录。以下记录接续 0.1.0，保留原始研究及开发历史。

1. 复查项目后，从 master 的 448a34d 继续。核对 Winc 官方 dev，检出 74505b3f9768c1325d2309ea5597ac07cb7b75ad。布局、窗口顶栏、侧栏、状态栏和主题基准见 tools/winc/checks.json。当前 Winc 应用与编辑器、IDE 布局和语言服务相互依赖。综合体积、现有功能与上游许可，采用独立实现的 CPUI 外壳。保留 Antheia 携带的老版本组件和原署名。本次没有修改 third_party。
2. src/winc/ 负责主题、窗口控件及标签栏。src/editor.rs 是 Antheia 唯一的应用编辑器适配入口。src/app/ui.rs 分派事件，src/app/ui/ 分管侧栏、文档与面板。保留 SQLite 库、文件和托盘逻辑，在会话中增加带默认值的 workspace 偏好。优先匹配 Winc 外框、尺寸、颜色、导航和状态栏，保留一排笔记分类与 Markdown 快捷操作。新增搜索与大纲视图、收起与调整侧栏、主题、历史导航、页签固定与拖动排序。Ctrl+Shift+B 经 Antheia passthrough 处理，避免误加粗。
3. tools/update-winc.ps1 读取官方仓库或本地 Git 对象，锁定提交，验证来源标识、主题字段、范围、明暗对比与许可基准。tools/winc-values.ps1 只生成 42 个数值和版本标识。上游布局逻辑、编辑器、依赖不会自动合并。用 pwsh -File tools/update-winc.ps1 -Build 执行更新、常规测试、release 编译、许可收集和验包。-Check 仅比较，-Path 指向本地仓库时配合 -Build 离线执行。tools/build.ps1 -Offline 用当前固定版本。精简 tools/licenses.ps1 重复读取，tools/package.ps1 核对 PE、版本和 ZIP 内容，仅收集清单文件。程序已运行时避免替换原 EXE。后续若升级 Winc，先复核比对警告和实际渲染图，再更新审核基准。只想恢复旧参数可指定 -Ref 和旧 SHA 重新构建。详见 README 与 THIRD_PARTY。
4. 初测发现中文字宽估算导致截断，改按 CPUI 字体测量，优先保障活动页。菜单定位改为对齐按钮，实测快速切换未保存圆点为关闭图标时点击可能漏掉，已保留同一点击区域并加拖动后点击的回归用例。验证资料见 [验证记录](./验证记录.md)。
5. Windows 上实际运行 pwsh -File tools/update-winc.ps1 -Build 核对官方 dev，另跑 pwsh -File tools/update-winc.ps1 -Path "$env:LOCALAPPDATA\Codex\TreeNotes-P0\winc-ui" -Build 验证离线编译与打包。保留该上游 Git 检出用于离线复核，另存 Clippy 在本机项目专用 rustup 下，未修改用户全局工具链。工具自测 25 个断言、根项目常规测试 30 项和 release 含性能用例 31 项均通过。第一次 Clippy 发现解引用、路径前缀条件和单字符追加等四个旧提示，等价清理后 cargo clippy --locked --offline --no-deps --all-targets -- -D warnings 与 cargo fmt --check --package qinote 通过。
6. 原有 dist/qinote.exe 0.1.0 仍有用户进程，未操作该进程和正式库，核对原 EXE 哈希未变。本次启动均指定隔离测试库。原生首次尝试取进程默认窗口时读到空标题，另一次关窗后又出现空标题句柄。改为枚举仅属于测试 PID 且标题包含 QiNote 的主窗口，按该句柄校验可见性后，关闭隐藏、重启唤回、会话文件与临时目录清理通过。在最终离线产物上复测通过。探测结束只终止本次测试实例，不能当作真实托盘菜单「退出」验收。入口与回退见 README。直接切换版本前先在旧程序整库备份并用 Ctrl+Q 退出。新版仍可读取旧库和会话。旧包保留在 dist/QiNote-0.1.0-win-x64.zip。未测试真实用户数据或实际降级。
7. 本机交付 dist/QiNote-0.2.0-win-x64/qinote.exe（11,947,008 字节）及 dist/QiNote-0.2.0-win-x64.zip（6,273,366 字节，SHA-256 为 29F6D411ED9B737506B6CA5A3BD3C2E2AB980E9F1E080570EA68DF6F27EF255D）。三轮单独测试后补入验证记录，使用已编译的同一 EXE 重打包，再按字节比较 ZIP 和目录的 40 个文件，确认未打入笔记。dist/QiNote-0.2.0-light.png、dark、menu、outline、switcher 是用隔离合成库生成的界面预览，QA 摘要见 dist/QiNote-0.2.0-tests.txt。性能存在波动，500 篇下 10 KiB 切换中位 14.09–15.02 ms，高于旧版单轮 9.65 ms。10 KiB 输入中位 3.24–3.41 ms。1 MiB 密集文档仍有明显停顿。后续需同机交叉基准、真实 IME 与跨屏复核，切勿把数值更新当成 Winc IDE 功能合并。项目仍无 Git 远端或部署服务器，按约定仅提交本地 master。交付后保留工具与离线源码缓存。
8. 实现与验证记录提交 5f88c5f。Git 工作树核对干净，未配置远端。测试实例的库、进程和 Winc 工具测试夹具已清理，只剩原有旧版程序。对项目外 %LOCALAPPDATA%\Codex\TreeNotes-P0\uiqa 中本轮生成的日志与离屏图按清单执行批量清理时，自动审核返回 blocked by policy，未提供更具体原因。复查保留 31 个文件共 1,614,871 字节，无库目录，不参与构建或交付。已另存交付所需的截图和脱敏测试摘要。

## 0.1.0 进展 · 2026-12-30

用户在研究后明确同意按建议开始创建。项目名暂定栖页 QiNote。Windows x64 首版已进入本地试用验证，保留研究结论和最初范围如下。入口见 [README](./README.md)，源码从 [main.rs](./src/main.rs) 进入。Git 初始分支 master，未配置远端或已有部署服务器。

## 初始范围 · 2026-12-30

仅第一阶段技术研究和方案。用户要求完成后等待确认，再开始正式开发。当前目录是新建的 Git 工作树，初始 master 无提交、无远端，未发现旧交接。无发布或部署目标。参考附件仅作待核验线索，未确认开源方式。

- Windows、本地离线、几百篇笔记。优先编辑性能、低内存、单 EXE，兼顾 Markdown 即时编辑、本地图片及普通附件，未来可选择接入原版 Inkstone。
- 用户后续明确树基于多层 Tag，目录层级不参与本地分类。同一笔记可在多条标签路径下出现。默认单标签页，右键或向标签栏拖外部文件新开。关闭窗口进托盘，真正退出免问并恢复上次会话，单关脏页可询问。
- 先查实际工作树和附件，以 grilling 核对边界。在独立临时目录检出 Winc、Antheia、Inkstone，复核旧版授权与同源文件，核验 Windows 发布包摘要，运行上游原有基准及 Inkstone 单测、仅回环本地 Worker 实验，未写应用实现。脱敏结果和复现入口随方案整理。

## 第一阶段交付 · 2026-12-30

1. [技术方案](./Windows-多层标签树笔记-第一阶段技术方案.md) 第 1 节是交互约定，2–3 节是源码与许可，4–5 节是编辑与数据，6 节是同步，7–9 节是测量、预算、风险和计划。已按固定 Git 对象检查 103 处源码路径与行号范围。Winc 74505b3f、Antheia aa355bb3、Inkstone f59087f6。Antheia 随附的 53 个 Rust 文件与 Apache 时期的 Winc d92e169 同路径内容一致。
2. [原版实测](./Windows-原版实测.csv) 共 47 条，45 次正常结束，2 次 Winc idle 在采样后按计划停止，所有输入文件哈希保持不变。原版 Winc v0.4.0 使用 WINC_BENCH，Antheia v0.3.1 使用 --shot。预检超时后延长等待并复测。编号大文档、慢帧和离屏增量画面差异须在 P0 复核，不能据两套入口给出编辑性能排名。
3. Inkstone 原版 30 个测试文件、183 项通过。本机模拟的原版 Worker 验证完整标签匹配、空节点、父子改名语义、旧 rev 拒写、501 篇分页追赶、PNG 与普通附件往返。首次表单 400，另起临时数据目录更换 multipart 客户端复测成功。另测 SQLite 500 篇两档文本、中文命中和小库备份逐篇核对。未用真实线上服务，未测试新产品、实际中文输入法、完整备份恢复或真机关机。
4. 研究建议为 Antheia 编辑组件加配套 CPUI，自建 Windows x64 外壳，SQLite 持久化 Markdown、标签及草稿，附件独立，支持导出。默认父级汇总去重、拖入增加归属、外部文件不自动写回是待确认建议。未来用完整标签路径对接 Inkstone，保留其独立目录字段。原版网页不会按父级自动汇总。
5. 已停止临时 Worker 并复查回环端口。初次批量清理受执行策略阻止，改为核对归属后按明确路径清理。临时工作目录、依赖、测试库、临时账户数据和发布包均已清理。项目仅本地研究资料，未提交、推送或部署。下一步等用户确认后再执行 P0，不预先创建软件、仓库或云资源。

## 第一次开发 · 2026-12-30

1. 用户确认启动，沿用前一阶段的行为约定。检查工作树、原交接和方案，再取回 Antheia 固定提交 aa355bb3 的编辑链、配套 CPUI 和原附 Winc 组件。独立创建 Windows 外壳，不含上游应用、远程图片、Inkstone 客户端或服务。许可在 [THIRD_PARTY.md](./THIRD_PARTY.md) 以及发行包的 licenses。未改上游远端。
2. 本机没有可用 MSVC。开发工具安装在本机用户目录 %LOCALAPPDATA%\Codex\TreeNotes-P0，Rust 1.101.0 的 x86_64-pc-windows-gnu 工具链、LLVM-MinGW 20261215、依赖和编译缓存与项目分开，未改系统 PATH。首次按 LLVM 默认路径找不到 libgcc，改用 Rust 自带 CRT 与库。GNU ld 输出在 Windows 程序启动阶段异常退出，调试器指向 GetCurrentThreadId 导入。换用 clang 驱动的 LLD 解决，.cargo/config.toml 固定 GNU 目标参数。构建入口为 tools/build.ps1 和 tools/licenses.ps1，要求 PowerShell 7.2 以上。
3. src/app.rs 管理活动文档、延迟加载、会话与自动草稿。src/app/ui.rs 提供分支树、多标签筛选、右键新页、编辑和文件操作。src/platform.rs 管理库锁、窗口与托盘。src/store.rs 使用稳定 ID 和 SQLite，标签与物理目录相互独立。src/files、src/files.rs 和 src/backup.rs 处理本地附件、外部文件保存保护、导出及快照。图片路径与缓存限制位于 third_party/antheia 下的编辑链。默认 %LOCALAPPDATA%\QiNote，启动目录的 portable 标记和 --library 可选。
4. 初测标题回车不能新建，改用输入框 submitted 事件，快捷键脚本更正为 CPUI 的 ctrl-n 语法。滚动测试修正方向并加入实际位移断言，逐像素比较滚动和全绘结果。减少干净切换时的重复写入，工作库与会话库启用 WAL 和 FULL，保留 SQLite 快照备份。原生窗口测试又发现菜单退出只置标记可能没有后续 update，改用当前帧检查保存结果并 ui.quit，托盘仍由平台事件唤醒。
5. 最终根项目常规测试 23 项通过，release 含离屏性能用例共 24 项通过。三个上游组件另有 13 项定向测试通过。曾因编排命令拼接错误重跑旧二进制，该次未计入，重编后核对新增退出回归在 24 项内。实机检查窗口关闭进托盘、二次启动唤回。150% 缩放系统窗口的外部模拟点击没有稳定打开退出菜单，未声称实际菜单点击通过。独立副本中原生 CPUI 窗口运行到即将退出时写入草稿，同帧请求退出，返回后成功重新获得锁、恢复未提交正文。未用正式库。详见 [验证记录](./验证记录.md) 与本机 dist/测试结果.txt。
6. 输出 dist/qinote.exe，11,821,056 字节。压缩包 dist/QiNote-0.1.0-win-x64.zip 为 6,215,737 字节，SHA-256 为 080170923CA5F8CCA232CE9655E569F73330CBC22DC8971464A3FE37F92BAF71，40 个文件逐项核对内容哈希。dist/栖页界面.png 为离屏预览。依赖清单含 170 个锁定包。dist 按 .gitignore 保留在本机。未建立远端、推送、发布或部署。
7. 清理 7 个隔离启动库、原生回归副本、上游独立测试目录、临时安装包、编译日志和中间截图。工作区外的 %LOCALAPPDATA%\Codex\TreeNotes-P0 保留 Rust、LLVM-MinGW、Cargo 缓存和 target。自动审核拒绝强制递归清理。改用核对后的具体路径，临时 Antheia 检出目录在清理隐藏 .git 时未能完整移除，后续审核仅返回 blocked by policy，残留约 12 MiB，不参与构建。没有遗留笔记程序测试进程。
8. 目前是可试用版本。后续优先定位 1 MiB 高密度独立编号文档约 88 ms 的单字输入中位耗时、复杂文件首次排版、外部大草稿的会话序列化开销。补测真实中文 IME、原生菜单与托盘鼠标、资源管理器拖放、高 DPI 切换、关机和写入失败。笔记拖至标签为增加归属，移动分支通过重命名完整路径实现，尚未做分支拖动和手动排序。同步仍只在第一阶段方案中，不会访问网络。
9. 本机 Git 未配置提交身份，首次提交被 Git 拒绝。仅对本次本地提交指定 Codex 和保留的无效邮箱域名，不更改全局或仓库配置。
