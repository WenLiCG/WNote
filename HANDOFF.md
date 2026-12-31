# Windows 树状笔记软件交接

## 2026-12-31 · WNote 源码交接与首次上传

用户要求先完成交接，再新建 GitHub 仓库 WNote 并上传代码。目标为 [WenLiCG/WNote](https://github.com/WenLiCG/WNote)，未指定公开范围，按私有库处理。沿用本地 `master` 和全部 11 次既有提交。程序版本仍为 0.4.2，源码基线 `86f4a43`，本次只补齐文档和仓库交付。没有服务器部署目标，未启用在线笔记同步。

- 接手先看 [使用与构建](./README.md)、[验证记录](./验证记录.md) 和 [第三方许可](./THIRD_PARTY.md)。入口是 [src/main.rs](./src/main.rs)，界面和大纲在 `src/app/ui/`，编辑器在 `src/editor.rs`，笔记库在 `src/store.rs`。使用 Windows x64、PowerShell 7.2+、Rust GNU 和 LLVM-MinGW，依赖就绪后运行 `pwsh -File tools/build.ps1 -Offline`。运行验证用 `--library` 指向临时库，保留真实笔记与备份。
- 上传前核对 Git 对象、历史路径、敏感内容及忽略规则。原工作区仅有本交接修改及已引用的 [EdgeEver 评估](./WNote-EdgeEver-同步接入评估.md)，两者一起纳入版本管理。保留源代码、锁文件、资源、构建工具和随项目提供的第三方源码。排除 `dist/`、`target/`、`notes-data/` 和 SQLite 数据。下文中本地发行包及截图路径仅供原机核对。0.4.2 的 EXE 和 ZIP 已复算 SHA-256，与下方记录一致。
- 如需恢复原始程序源码，可在独立目录检出 `86f4a43`。应用回退见下方 0.4.2 记录。后续优先完善本地功能，跨显示器 DPI 切换仍待真机验证。
- 交付结果：先完成并提交交接 `e0b4f53`，再创建私有仓库，确认空库后推送。已将 `origin` 关联到上述 GitHub 仓库，默认分支与本地跟踪分支均为 `master`。从 GitHub 独立克隆时有 12 次提交、657 个文件，`git fsck --full` 通过，提交和目录树与本地一致。使用 Rust 1.101.0 在该副本执行 `cargo test --locked --offline`，82 项通过、0 项失败，按原设置跳过 1 项性能基准。复查副本干净后清理完毕。最后仅补记本条结果，未重新打包或发布二进制文件。

## 当前优先级 · 2026-12-31 · 先完善本地功能

用户决定暂缓在线同步，下一阶段优先完善 WNote 的本地功能。已保留 [EdgeEver 同步接入评估](./WNote-EdgeEver-同步接入评估.md) 和下方的实验记录。EdgeEver 与 Inkstone 均为候选，尚未选定同步后端。本轮仅更新记录，程序仍为 0.4.2。

2026-12-31 用户询问 0.4.2 所在位置。已复核 [直接运行 WNote.exe](./dist/WNote.exe) 和 [便携压缩包](./dist/WNote-0.4.2-win-x64.zip) 的 SHA-256，均与下方发布记录一致，未启动或重编程序。

## 版本进展 · 2026-12-30 · WNote 0.4.2

用户要求把文档大纲按钮移至截图中正文工具栏右上方，列表移至文章右侧。先核对项目交接、本地 master 2c517dd 与旧版运行状态，当时 0.4.1 正在运行，未关闭用户进程或打开真实笔记库。

1. src/app/ui.rs、ui/document.rs、ui/sidebar.rs 移除左侧大纲入口，笔记和外部文本文件共用工具栏最右端的 ListTree 按钮。右侧大纲只分割正文，保留顶部标签栏与工具栏，左侧搜索或标签独立使用。CPUI 原有分隔线可调宽，标题复用 Antheia 解析结果和虚拟列表。首次收起，展开后默认 220 逻辑像素，随主区宽度限幅，开关和偏好宽度记入本机会话。图片、十六进制和缺失文档暂时隐藏。按页面隔离列表状态，托管正文的磁盘摘要也参与大纲缓存键，避免同 ID 重载后沿用旧标题位置。
2. 更新 Cargo.toml、Cargo.lock、README.md、src/app/tests.rs 和 tests/disk.rs。使用既有离线 Rust 工具链。第一轮 81 项通过，补充左栏搜索、外部文件、标题跳转、重载和会话验证后 fmt、严格 Clippy、tools/build.ps1 -Offline 与 82 项测试通过，1 项专用基准未跑。核对浅色、深色、搜索和窄窗 1.5 倍 CPUI 离屏截图。
3. 沙箱文件系统初始化异常后经授权使用本机环境。打包时旧进程已经退出，脚本按默认流程更新了 dist/WNote.exe。首次 Win32 测试发现窗口实际为 144 DPI，测试进程坐标受系统缩放影响，在点击前中止。调整测试线程 DPI 感知后，在隔离库实际启动新版，验证右上角开关、第二和第三行标题跳转、拖动宽度 220 到 248 逻辑像素、隐藏后结束测试进程再启动时恢复、右栏关闭和原 Markdown 字节不变。测试进程与临时库均已清理。未测跨显示器拖动。详见 [验证记录](./验证记录.md)，预览 dist/WNote-0.4.2-outline-{light,dark,search,narrow}.png，日志 %LOCALAPPDATA%\Codex\TreeNotes-P0\qa042。
4. 文档更新后用同一 EXE 重打包。dist/WNote.exe 为 12,694,528 字节，SHA-256 为 CF690DEE5B0F7CCE95D9FA6A74CCD822CE590EBF52FCEB39803FBD3FFFBF6AEE。dist/WNote-0.4.2-win-x64.zip 为 6,680,474 字节，SHA-256 为 BF7448B3654A8ADBEB15041AD6D2D63D1363BD9E1FCF71C34217981C04967A8B。验证 40 个唯一路径的 CRC、逐文件内容及原文档。旧版压缩包和所含程序的 SHA-256 已与 0.4.1 记录核对，回退时先 Ctrl+Q 退出新版，再解压 dist/WNote-0.4.1-win-x64.zip 使用原库。仅本地 master，项目无 Git 远端或部署服务器。

### 2026-12-31 · Markdown 来源与 Antheia 复用范围

用户询问当前 Markdown 来源及采用的 Antheia 内容。核对 master 86f4a43、0.4.2 EXE 哈希、dist/licenses/packages.tsv、Cargo.toml、THIRD_PARTY.md 和实际调用。直接使用 Antheia-MD 0.3.1 的 view、engine、theme、io，间接使用 text、md、typeset、media。md 以 pulldown-cmark 解析，部分语义与排版移植自早期 Winc。大纲提取及跳转由 Antheia 提供，工具栏、面板、偏好和笔记管理由 WNote 实现。仅补记答疑，无程序改动、构建或发布。

### 2026-12-31 · 当时为何未直接采用 Winc Markdown

用户追问历史选型。复核第一阶段方案 §2、§3、§7、原版实测及本机 Winc 74505b3f 源码。winc-preview 可独立解析，完整即时编辑涉及 winc-app 和 winc-editor。Antheia 的 DocEditor 可独立接入 WNote，保留单一文本与排版模型。许可差异是次要因素，原测试入口不同，不能据此给两者的输入性能排名。仅补记答疑，本次未变更技术路线或程序。

### 2026-12-31 · GitHub Actions 上游同步可行性

用户询问以后能否自动跟进 Winc 和 Antheia。复核 86f4a43 的 tools/update-winc.ps1、winc/checks.json、构建与许可脚本、Antheia 8 个本地修改标记文件及 GitHub Actions 文档。建议按上游分别锁定提交和提 PR，Winc 仅导入 42 项主题参数，忽略纯版本变动，Antheia 按清单取组件并重放补丁，Windows 上验证后提供测试包。当前无 Git 远端或工作流，本次只讨论方案，未新建仓库、启用任务、修改程序或发布。

### 2026-12-31 · EdgeEver Windows 同步原理、增量代码和 EXE 评估

用户要求研究 Windows 与网页端同步及接入 WNote 的成本和优化。复核 master 86f4a43、0.4.2 成品和既有 Inkstone 调研。通过 GitHub 核对 EdgeEver v2.84.0（75690e68），读取桌面 Electron/Rust、网页同步队列、服务端接口和数据库迁移。详见 [同步接入评估](./WNote-EdgeEver-同步接入评估.md)。原版工作区增量接口拒绝仅授权特定笔记本的令牌，普通正文使用版本、服务端哈希和编辑会话，标签及原位更新的资源需要单独核对。

内存 SQLite 使用上游 0013 触发器和游标查询，简化表模拟 500 篇 10 KiB ASCII 内容，8 页收到 500 个不同 ID。临时副本同配置离线编译 A/B，12,696,064 → 12,815,872 字节，WinHTTP、JSON 和 SQLite 样本净增 117 KiB，已核对导入，未运行或联网，临时材料清理完成。完整普通双向同步含附件估计增加 3,900–6,500 行生产代码、0.55–1.30 MiB。仅调研及文档，未接入服务、未修改正式源码或 EXE、未访问真实库和账号、未发布。下一步若确认立项，先做隔离实例的 Markdown、附件、并发及断线重试往返。

## WNote 0.4.1 · 2026-12-30

用户选定附件中的蓝色折角纸页 W，要求改名为 WNote 并重新编译。先核对本地 master 59e0912、交接和实际选稿。此前同名候选有差异，最终按 assets/w-six/preview.png 中 C 折页使用该目录的 c-light.ico 与 c-dark.ico，撤下本轮试选的临时副本，保留历次原稿和记录。无新依赖。

1. Cargo.toml、Cargo.lock、assets/wnote.rc 与 build.rs 更新版本和 Windows 元数据。资源组 101 用于默认文件图标与浅色，102 用于深色，各含 10 档。空编辑区在 src/app/ui/document.rs 按需取同一图标中的 64 px PNG。src/platform.rs 根据 CPUI 实际主题刷新大小窗口图标与托盘。主菜单、标题、侧栏、托盘、欢迎笔记和新备份名称改为 WNote，同步工具脚本、README、第三方声明及自动化测试。
2. 保留旧版数据格式、默认 %LOCALAPPDATA%\QiNote、QiNote.library.json、便携 qinote.library.json、notes-data、锁和同库唤回消息。升级前备份并按 Ctrl+Q 完全退出原程序，便携用户把新 EXE 放到原目录。旧笔记、标签和历史元数据不改名。未访问真实笔记库。需要退回时，完全退出新版，使用原版 0.4.0 和原库或升级前备份。旧版编译产物 %LOCALAPPDATA%\Codex\TreeNotes-P0\target\release\qinote.exe 的哈希与原发行版记录相符。
3. 修正构建脚本的 Clippy 分块读取提示后，fmt、严格 Clippy 和 tools/build.ps1 -Offline 通过，81 项通过，1 项显式性能采样未跑。初次实测预期版本子目录，核对后实际产物在 dist 根目录。后台模拟点击未改变会话，先分别验证明暗主题启动，再将独立测试窗口置前，实际通过菜单由系统切至深色再到浅色。96 DPI 下 WM_GETICON 位图准确切换，20 帧资源字节均匹配，托盘注册、关闭隐藏、新旧同库唤回、旧会话和自选目录恢复通过。未做多屏实测或逐像素检查系统托盘和资源管理器缓存。测试实例和临时库已清理，见 [验证记录](./验证记录.md)。离屏截图在 dist/WNote-0.4.1-empty-light.png、-empty-dark.png 与 -simple-menu.png，构建日志在 %LOCALAPPDATA%\Codex\TreeNotes-P0\qa041。
4. 更新说明后用同一发行程序重打包。dist/WNote.exe 12,689,920 字节，SHA-256 为 D3839AD748F93E77BB7AE6DE1690EAA7C3595951484FF1FA1EB721E5287591D4。dist/WNote-0.4.1-win-x64.zip 6,672,089 字节，SHA-256 为 6663E875A7AC562245F9E43530E50088D2911B6F77018657BE0F119007FC824B。CRC、40 个唯一路径、逐项字节和说明原文校验通过。按现有方式本地交付，未配置 Git 远端或部署服务器。后续如更换图标需一起验证两个主题和最小尺寸。

## 0.4.0 进展 · 2026-12-30

用户确认按推荐方案实现单库目录更换、从外部直接增删改名，并保持几百篇笔记下的启动速度。以下接续 0.3.1 后两条咨询。先读交接，核对本地 master 和启动链路。基于 f3e9cfa，仍为 Windows x64、本地、按笔记 ID 分附件、以多层标签组织，Winc 界面参数与 Antheia 编辑器独立，未引入新依赖。

1. src/app/directory.rs、src/library.rs 和 src/app/ui/ 增加「更换笔记库目录」「刷新笔记库」及 F5。每个窗口只有一个活动根。普通目录可原位切换或逐篇合并已保存笔记，空目录可复制整库含会话再切换或创建空库。保留原库，禁止目录重叠。默认路径配置在 %LOCALAPPDATA%\QiNote.library.json，便携模式使用程序旁 qinote.library.json。--library 显式路径不更改偏好。切换前记录草稿和会话，获取目标锁并完成打开和配置写入后更换当前库。
2. src/app.rs、src/app/monitor.rs、src/app/watcher.rs、src/store.rs、src/store/markdown.rs、src/store/sync.rs 改用延迟全库检查，保留 v2 现有布局。首帧后低优先级线程完整校验，ReadDirectoryChangesW 合并短时间事件，重新聚焦做增量核对，F5 复查。仅自动收录根目录 UTF-8 普通 .md，新文件 32 MiB 上限。可重建的 file_identity 辅助表和可靠改名事件保留 ID。不可可靠判定时旧记录缺失、新文件另立，不以同内容猜改名。外部缺失可找回或移入回收站，内容冲突可保留两份或明确丢弃草稿。保存核对编辑时的原摘要，避免自动检查抢先改变保存基准。
3. src/backup.rs、src/files.rs、src/files/assets.rs、src/library.rs 核对托管附件和安全相对资源，缺失正文使用通过摘要校验的缓存单独放在 missing/，未登记的普通 Markdown 阻止备份。合并逐篇提交，不导入源库未保存草稿、回收站和本机会话。备份不包含设备会话，迁移含外部草稿时请用整库复制或退出后复制完整目录。普通资源使用整库备份，单独 Markdown 导出仍限托管附件。README.md 和验证记录.md 已更新。
4. 增补 src/app/tests/disk.rs 及各模块测试。首轮发现备份未接入相对资源、CPUI 首帧多次布局导致后台启动过早，已分别接入复制并以帧时钟判定。修正 Clippy 字节块读取提示，复核修正先于通知加标签造成正文基准错配、备份或导出刷新后旧编辑页无法记草稿、含空字符的外部文件污染缓存。一次并发构建遇可执行文件占用，错开链接后复验。最终 fmt、严格 Clippy 和 tools/build.ps1 -Offline 通过，79 项常规测试通过，显式性能用例未跑。CPUI 离屏图见 dist/QiNote-0.4.0-*.png。实跑两版发行 EXE，每版 500 篇、每篇 10 KiB、20 个标签，预热 1 次后交替启动 3 次，进程创建到窗口可见的中位数从 726.6 ms 降至 385.3 ms。新版另测托盘与单实例、500 条文件身份和运行中增改、改名、标记缺失。
5. 说明文档更新后用同一 EXE 重新打包。dist/qinote.exe 12,532,224 字节，SHA-256 为 0C5703059524F91B363F5CEB89CF51CE71BE54A062C576B8301EAFA34E5FC7EB。dist/QiNote-0.4.0-win-x64.zip 6,523,494 字节，SHA-256 为 E871546159A8790FA1F9E1C72FF28BAE384FD2ED2CA913F2737ED1B5F172FBA2。ZIP 校验 CRC、40 个唯一路径和对应文件字节均通过。 详见 [验证记录](./验证记录.md)。保留 %LOCALAPPDATA%\Codex\TreeNotes-P0\qa04 下的验证日志与截图。未修改或迁移真实笔记库，未主动关闭用户的旧程序。只处理本次独立测试实例和临时库。未手动操作原生目录选择框，未实测断电、多机并发或网络盘。未配置 Git 远端，无既定部署服务器，仅本地构建交付。升级先整库备份，Ctrl+Q 完全退出旧版，便携版注意随附路径设置和数据。回退请用旧版打开升级前备份的独立副本，保留新版工作库。

### 2026-12-30 · 浅色与深色应用图标选稿

用户要求先用 imagegen 为当前主题生成四套浅色与深色图标。核对 assets/qinote.svg、build.rs、src/platform.rs 及 src/winc/generated.rs，原图标为绿底折页与叶片，窗口小图标同时供托盘使用。本轮只提供候选稿，未替换资源，未改程序、编译、发布或操作笔记库。

使用内置 imagegen 分别生成 A 叠页、B 栖鸟、C 书签 Q、D 枝叶，按每张浅色稿生成对应深色版。dist/QiNote-icon-study/ 内 a-light.png 至 d-dark.png 共 8 张透明底 1254 × 1254 PNG，prompts.md 记录各次提示词。逐项核对原图哈希、尺寸及透明通道。用 Edge 独立临时配置渲染 preview.html，查看 preview.png 中真实主题底色上的 120、16、24、32 px 效果。自动审批阻止递归删除测试目录，确认目录归属后将本次专用临时配置移到系统回收站，核实原临时路径已清空。dist/QiNote-icon-study.zip 包含上述 11 个文件，逐项哈希一致。待选定方案后再处理小尺寸精修、ICO 与窗口和托盘主题切换，尚未实机验证托盘显示。

### 2026-12-30 · W 主题四套图标选稿

用户要求重新以 W 为主题做四套浅色与深色图标。核对当前主题和前一轮记录，内置 imagegen 生成 A 折带、B 飞翼、C 书页、D 墨迹四款浅色稿，分别以对应图为目标生成深色稿。保留上一轮全部文件。dist/QiNote-W-icons/ 下 8 张独立 PNG 均为 1254 × 1254、32 位带透明通道，逐张确认四角透明、复制前后哈希一致。提示词记录于 prompts.md。沙箱 PowerShell 初始化延迟，改用已获准的独立 Edge 临时配置，渲染 preview.html 并检查 preview.png 中两种实际背景和 120、16、24、32 px 效果。测试配置已移到回收站并复核原路径清空。dist/QiNote-W-icons.zip 内 11 个文件逐项校验一致。建议优先 A，小尺寸 W 清晰。仅交付选稿，尚未替换 EXE 或托盘图标，未实测 Windows 托盘显示，不涉及产品代码和发布。

### 2026-12-30 · W 图标选稿 02

用户希望改善上一轮 W 图标过于单调的问题，提供深色圆角底座、白色折带和蓝色末端的参考图。按浅深色配对继续，用内置 imagegen 参考原图生成 A 瓷白折带、B 极光玻璃、C 翠色书页、D 琥珀笔锋四款深色稿，再以对应深色图生成浅色稿。各版保留独立圆角底座。dist/QiNote-W-studio/ 下 8 张 1254 × 1254 的 32 位 PNG 与生成文件逐一核对哈希。保留生成时的透明通道，D 深色左上角透明度通道值为 1/255。prompts.md 记录实际提示词。沙箱文件系统初始化失败后通过授权核对项目，使用临时 Edge 配置渲染 preview.html，检查 preview.png 中两种实际背景下 120、16、24、32 px 效果。A 最贴近参考，B 色彩更丰富，D 的细笔尖在 16 px 下较弱。核对独立测试配置归属后将其移到回收站并确认原路径清空。dist/QiNote-W-studio.zip 的 11 个文件逐项哈希一致。仅为选稿，前两轮原件和程序图标均保留，未进行 Windows 托盘实测、编译和发布。

### 2026-12-30 · 五套 W 矢量图标

用户要求为项目创建五套不同风格的 W 图标。沿用选稿流程与栖页浅深两套主题，未指定替换现用图标。核对 HANDOFF、assets/qinote.svg、ICO 目录、src/platform.rs 与主题色后，绘制 A 新芽、B 蓝笺、C 字印、D 流光、E 像素。16、20、24 px 用独立小稿，校正叶脉、书脊占位、衬线和像素对齐。建议优先看 B，深浅背景互换时书本和 W 仍易辨认。未替换原资源或修改程序、笔记库及前几轮选稿。当前窗口与托盘共用小图标，尚未接入主题切换或在实际托盘中验收。

交付见 dist/QiNote-W-five/preview.html（自包含）和同目录 preview.png，另有 dist/QiNote-W-five.zip。每套分 light、dark，均含常规及小稿 SVG、透明 1024 px PNG 和 10 档 ICO。可选设计工具位于 tools/w-icons/，artwork.cjs 是图形源，preview.html 是模板。Node 可解析 sharp 时在根目录执行 node tools/w-icons/export.cjs，另有 Playwright 和 Edge 时执行 node tools/w-icons/check.cjs 复核并生成总览图。与 Rust 构建独立，本机复用已有工具，未新增运行依赖。导出目录受 Git 忽略，ZIP 需另行打包。仅在本地 master 保存本轮源文件与交接，未配置 Git 远端或部署服务器。

初版文件链接在 Edge 本地打开时未触发下载，改用内嵌资源。Edge 159 在 320 至 1375 px 七种宽度通过布局与弹窗测试，检查键盘开关、焦点返回及全部下载内容，实际下载 A 浅色三种格式并核对字节。核验 SVG、透明 PNG、ICO 各帧，Win32 LoadImageW 逐一加载 10 个文件的 100 个尺寸并核实像素尺寸与 32 位色深。ZIP 内 42 项 CRC 与原件字节检查通过，SHA-256 为 03a6d156ad79465dc7a10e990597ae25125fc222fe80d25db164b8bf902dbc2a。临时验证脚本和过程截图已清理。

### 2026-12-30 · 六套蓝白 W 图标

用户将方向收敛为简约、美观、高级，指定内置 imagegen 参考三张附件重新做六套。先核对交接和现有工作树，每种参考拓展两款。A 切面、B 柔折为独立字标，C 折页、D 叠页为蓝色纸笺，E 瓷带、F 嵌蓝为瓷白与墨蓝圆角底座。每款分别生成浅深版本，保留原始透明 PNG。推荐 E，16 px 优先看 C。仅为选稿，未更换 assets/qinote.ico、编译 EXE、操作笔记库或实测系统托盘。旧选稿保留。

assets/w-six/ 存放 12 张原图、12 个 ICO、preview.png 与完整提示词 prompts.md。dist/QiNote-W-six/ 另含可离线使用和下载的 preview.html。B 原图宽 1499 或 1500、高 1049，其余 1254 见方。ICO 以原图按比例缩放居中并保留透明留白，未做逐像素精修。部分 PNG 边缘可测到 1/255 透明度，保留生成原件。12 个 PNG 的 SHA-256 与内置工具输出一致，Win32 LoadImageW 与位图检查通过全部 120 帧，范围 16 至 256 px。Edge 159 验证 8 个视口宽度、12 个入口、键盘及焦点、24 份嵌入文件，实际下载 E 浅色 PNG 与 ICO 并核对原件。已清理临时检查脚本和过程截图。

dist/QiNote-W-six.zip 含 27 个文件，CRC 与逐项字节比较均通过，SHA-256 为 0cb36dec9836a900b1d0acc1bd225ed835cb994bdb45dac2c1f495b636f744b8。仅本地 master 记录本轮候选资源及本条交接，未配置 Git 远端或服务器。

### 2026-12-30 · W 为主、融入 L 与 C 的构思

用户询问能否保持 W 主视觉并融合 L、C。查看交接和上一轮蓝白稿后，用内置 imagegen 做两张浅色背景适用的透明 PNG 试稿。A 共笔以柔折为参考，首稿 C 太抢眼，调整为左下 L 折角、右上小 C 卷边。B 合围以切面为参考，外框深蓝 L 与浅蓝顶边合成 C，保留完整 W。倾向 B，暂未定稿。assets/wlc-study/ 与 dist/QiNote-WLC-study/ 含两张图、对比图和 prompts.md。用 Edge 159 检查 16、24、32、48 px，16 px 下 A 的卷边难辨，B 的外框与 W 左上角间隙偏小。dist/QiNote-WLC-study.zip 四项 CRC 和文件字节核对通过，临时预览脚本已清理。未改正式资源或 EXE，未做深色配对、ICO 或实际托盘测试。无远端与既定服务器，本地 master 仅保存本次试稿与交接。

## 0.3.1 进展 · 2026-12-30

用户希望取消关闭时复制原件为附件，缺标题时回到原表单，多标签支持分号和两种层级示例，删除截图中主菜单的四个红框选项，将新建按钮放到原主题按钮的位置。

1. 先读 0.3.0 交接、核对截图和代码。src/app/ui/sidebar.rs、panels.rs 与 ui.rs 将新建笔记从侧栏第二行移到顶栏菜单左侧，保留页签栏加号。主菜单删除新建、搜索、打开外部文件和 Markdown 导出，只留整库备份、查看本地库、更换主题、关于和退出。原快捷键与拖放保留，新增 Ctrl+Shift+E 访问原有的 Markdown 导出。
2. src/app.rs、src/app/outside.rs、ui/panels.rs 取消未改动原件收录分支。可编辑外部文本保留复制为笔记。干净的图片、十六进制和只读预览直接关闭。已修改的十六进制可保留修改后的完整副本、保存到原位置并关闭、丢弃或取消。未改动文件仍可拖到库内正文插入附件。
3. 原来空标题的错误替换了对话框。现在在新建与属性表单内校验，点击和回车都会保留标签并重新聚焦标题。src/app/tag_input.rs 在输入处处理英文分号、中文分号和两种逗号，完整路径独立解析，保留名称内空格。旧标签里的分隔符预填时用反斜杠转义，不擅自拆分既有标签。src/store.rs 批量建标签用单事务并按实际 ID 选中生成的路径。更新 Cargo 版本、src/welcome.md、README 和验证记录。沿用既有数据库格式与 Winc 参数。
4. src/app/tests.rs 增补空标题回填、标签两例、旧名保留、无效路径回滚、关闭收录及菜单与快捷键回归。57 项常规测试、cargo fmt --check --package qinote 与 cargo clippy --locked --offline --no-deps --all-targets -- -D warnings 通过，未跑显式性能测试。核对 CPUI 离屏输出。pwsh -NoProfile -File tools/build.ps1 -Offline 构建，通过 0.3.1 独立库原生启动、托盘隐藏与唤回、重复进程退出和会话检查。只结束本次测试进程，隔离库和本轮临时测试目录已清理。日志及界面图保留在 %LOCALAPPDATA%\Codex\TreeNotes-P0\qa031，五张交付图在 dist/QiNote-0.3.1-*.png。未实测真实库或物理鼠标逐项交互。
5. 用同一 EXE 加上更新后的说明重新打包，核对 ZIP CRC、40 个唯一路径和所有文件字节。dist/QiNote-0.3.1-win-x64/qinote.exe 为 12,229,120 字节，SHA-256 为 C6EA1649DF15ABF7560F6B9DD1D10D97D581DA6C149329F8BA095234652FA858。dist/QiNote-0.3.1-win-x64.zip 为 6,377,729 字节，SHA-256 为 8C853EC22396DDC74B4151D9D117CB761B8F04467442E0ED90C103784C0EDB5C。本地 master 基于 c9a0238，未配置 Git 远端或服务器，无线上发布。保留运行中的 0.3.0 及原数据，切换时 Ctrl+Q 完全退出后启动新版。回退可用原 0.3.0 打开相同 v2 库，旧版无法解析新输入的分号列表。

### 2026-12-30 · 单库与外部文件操作咨询

用户希望只有一个活动库，询问「更换 MD 目录」的新增或替换方式，以及直接复制、修改、删除文件的行为。按 0.3.1（f3e9cfa）核对 src/app.rs、src/platform.rs、src/store.rs、src/store/markdown.rs、src/backup.rs 及 src/store/tests.rs。当前按目录加锁，--library 能指定目录，启动只校验已登记映射，不自动收录新文件。无草稿时重新加载已有正文会读磁盘，有草稿则保留且冲突时拒绝覆盖。外部删除不会进栖页回收站，丢失文件会阻止完整备份。建议单活动目录，新增只导入选定内容，替换切换路径并保留旧库。对根目录 .md 增量核对，新文件原地登记，可靠改名延续 ID，缺失待确认，保护草稿和附件。方案仅讨论，未实现，未访问真实库或运行构建，仅更新交接，不发布。

### 2026-12-30 · 目录检测对启动耗时的影响

用户询问直接管理磁盘文件和自动检查会否拖慢启动。复核 f3e9cfa 的 src/app.rs、src/store.rs 和 src/store/markdown.rs，确认窗口建立前同步核对全部已登记文件，含回收站，无草稿当前页还会再读。仅在临时目录复制存储与文件模块，给 index_files(false) 加计时，沿用本地缓存发行依赖，rustc 采用 opt-level=2、thin LTO、4 个 codegen units。首次编译参数太长、随后依赖选到缺存储功能的 windows-sys，改用响应文件并选用 0.61.2 后编译成功。测试库分别为 1、100、500 篇 10 KiB 的合成 UTF-8 笔记，至多 20 个分组，不含附件和草稿，文件不变，每档预热 2 轮，取 15 轮中位数。单位 ms，Store::open 分别为 6.568、55.716、353.262，其中原有 index_files 为 0.647、50.209、344.292。附加的根目录枚举和文件名、长度、修改时间与内存基线比对为 0.356、0.501、1.511。另测会话读取、笔记与标签列表及单篇加载合计 1.697、3.681、16.175。非完整进程冷启动或新版本提速实测。建议先恢复摘要和活动页，首帧后按变化增量核对，后台低优先级完整性复查，保留保存与备份校验。未更改产品、发行版或用户库，临时目录已清理，仅记录咨询，不发布。

## 0.3.0 进展 · 2026-12-30

用户确认把已保存正文放到磁盘，每篇笔记按稳定 ID 分管附件。补充要求为标签栏接受任意本地文件，常见文本默认直接打开，EXE、BIN 等可选择十六进制或文本。外部文件保存写回原路径，单独关闭时询问是否复制收录。保留原多层 Tag、窗口关闭到托盘、程序退出恢复会话。

1. 核对上版交接和界面、存储、备份、外部编辑流程。确认沿用 Winc 参数更新、Antheia 编辑和 CPUI 绘制。Cargo.toml 与 Cargo.lock 变更应用版本，未新增依赖。src/store.rs 与 src/store/markdown.rs 以库根 UTF-8 .md 为保存正文，SQLite v2 维护 ID、文件名与摘要、检索缓存、标签和独立草稿。自动记录草稿不改写正文。保存时校验原文件和草稿基线，改名遇重名自动编号，提交后再清理旧文件。缺失或损坏的已登记文件不静默重建。重启时重查映射文件，不实时监控目录，不自动收录目录中任意新文件。外部改名会破坏原映射。磁盘与数据库非跨介质原子提交，突然断电或改名中断可能留下额外文件。
2. src/files/assets.rs、src/files.rs、src/files/export.rs、src/backup.rs 实现 assets/<小写完整ULID>/<SHA-256>.<扩展名>，按篇去重，笔记改名时链接不变。旧库首次打开先校验并保留 library.v1-<ID>.sqlite，再为保存版、草稿、回收站迁移可识别的有效旧链接，保留旧平铺资源。整库备份带已保存的 .md、元数据、库内草稿和资源。右键可定位正文或打开附件目录。旧程序切换前先整库备份、Ctrl+Q 退出。要带上外部草稿须另存已退出的整个库目录。回退用全新目录恢复升级前备份或 v1 快照副本与旧平铺附件。禁止让旧程序对升级后的库做降级写入。步骤见 [README](./README.md)。
3. src/app/outside.rs、src/app/ui/file_ui.rs、src/app.rs、src/app/ui.rs 与 ui 下 document、panels，配合 src/files/external.rs 和 hex.rs 统一拖入与 Ctrl+O，处理批量队列、打开方式、预览、会话、单页关闭和收录。支持可读的本地普通文件。可编辑文本直接收录为 Markdown，保存后也能保留原格式作为附件。二进制连同未改动页一起复制，创建带链接的笔记。按当前分支设置标签。不自动搬运外部 Markdown 所引用的其他文件。Ctrl+S 原路径保存有冲突和只读保护。十六进制分页 4096 字节，Ctrl+G 转到偏移，限等长编辑，改后先保存再翻页。大文件保存同步写完整临时文件，可能等待。文本超过 32 MiB 或无法安全解码则只读预览最多前 64 KiB。src/welcome.md 更新首次引导。
4. 在 src/app/tests.rs、src/files/tests.rs、src/store/tests.rs 与 external.rs 中补回归。首次集成修正借用问题，离屏核对时修正十六进制选区起点、切回表格时的字节格式与多文件队列交互。校验主项目 fmt、Clippy 严格检查、53 项常规及 54 项 release 含性能测试。用本地 Winc 74505b3f 跑 tools/update-winc.ps1 -Path <本地检出目录> -Build，另跑 tools/build.ps1 -Offline -Benchmark。Release 性能用例首次直接调用输出为空，改用等待进程并重定向输出，三轮单独运行均通过。500 篇库检索中位数范围 5.62–9.44 ms，10 KiB 切换加绘制 9.43–10.91 ms。1 MiB 编号文章首帧仍需约半秒。记录、限制及复测命令见 [验证记录](./验证记录.md)。
5. 真实 0.2.0 程序建隔离库后注入合成数据，用新 EXE 升级成功，核对两代数据库完整性、正文与草稿分离、标签、图片原字节和摘要，再用 0.2.0 打开独立回退副本，复核原始数据。两次均核实原生关窗到托盘和二次启动唤回。拖放与选择面板通过 CPUI 输入与离屏渲染验收，尚未实测资源管理器物理拖放、用户真实库或物理断电。测试实例均已结束，临时测试进程与系统临时目录下的 qinote-qa-* 已复查。自动审批以策略拦截为由拒绝清理隔离库，含仅匹配样本文件的收窄方案。保留 %LOCALAPPDATA%\Codex\TreeNotes-P0\qa03 下的 native-v03、rollback-v03 两个合成库（合计 361,070 字节）和离屏图、构建与测试日志，不进入发行包。
6. tools/package.ps1 补查 dist 子目录中运行的旧版。保留用户的 0.2.0 实例和原始库，未代为退出或迁移，旧版本仍可用。更新使用说明、许可说明和实测记录后，以完全相同的 release EXE 重打包。独立校验 ZIP CRC、40 个唯一路径、磁盘副本和随包文档字节。新版路径 dist/QiNote-0.3.0-win-x64/qinote.exe（12,201,984 字节，SHA-256 为 0E8988B8537B134B84714294BDD323C3F8E6952AE807FCF57883EDD38FF588EE），dist/QiNote-0.3.0-win-x64.zip（6,367,759 字节，SHA-256 为 6855C96C6C20929037A581B6D5EAD9D437E9DCA6B7B37A541D26F0D868589C84）。预览图在 dist/QiNote-0.3.0-*.png。源码与交接在本机 master，前一提交 c2736ff。无 Git 远端或服务器目标，未对外推送及部署。下一步由用户备份并退出当前实例后切换新版，留意首次升级后的草稿、附件和外部文档保存体验。

## 0.2.0 进展 · 2026-12-30

用户要求尽量沿用 Winc 的视觉与交互，保留 Antheia Markdown 编辑器和自研多层 Tag，并让以后跟随 Winc 编译尽量简单。范围仍为本地 Windows 笔记，分类不依赖物理目录。以下记录接续 0.1.0，保留原始研究及开发历史。

1. 复查项目后，从 master 的 448a34d 继续。核对 Winc 官方 dev，检出 74505b3f9768c1325d2309ea5597ac07cb7b75ad。布局、窗口顶栏、侧栏、状态栏和主题基准见 tools/winc/checks.json。当前 Winc 应用与编辑器、IDE 布局和语言服务相互依赖。综合体积、现有功能与上游许可，采用独立实现的 CPUI 外壳。保留 Antheia 携带的老版本组件和原署名。本次没有修改 third_party。
2. src/winc/ 负责主题、窗口控件及标签栏。src/editor.rs 是 Antheia 唯一的应用编辑器适配入口。src/app/ui.rs 分派事件，src/app/ui/ 分管侧栏、文档与面板。保留 SQLite 库、文件和托盘逻辑，在会话中增加带默认值的 workspace 偏好。优先匹配 Winc 外框、尺寸、颜色、导航和状态栏，保留一排笔记分类与 Markdown 快捷操作。新增搜索与大纲视图、收起与调整侧栏、主题、历史导航、页签固定与拖动排序。Ctrl+Shift+B 经 Antheia passthrough 处理，避免误加粗。
3. tools/update-winc.ps1 读取官方仓库或本地 Git 对象，锁定提交，验证来源标识、主题字段、范围、明暗对比与许可基准。tools/winc-values.ps1 只生成 42 个数值和版本标识。上游布局逻辑、编辑器、依赖不会自动合并。用 pwsh -File tools/update-winc.ps1 -Build 执行更新、常规测试、release 编译、许可收集和验包。-Check 仅比较，-Path 指向本地仓库时配合 -Build 离线执行。tools/build.ps1 -Offline 用当前固定版本。精简 tools/licenses.ps1 重复读取，tools/package.ps1 核对 PE、版本和 ZIP 内容，仅收集清单文件。程序已运行时避免替换原 EXE。后续若升级 Winc，先复核比对警告和实际渲染图，再更新审核基准。只想恢复旧参数可指定 -Ref 和旧 SHA 重新构建。详见 README 与 THIRD_PARTY。
4. 初测发现中文字宽估算导致截断，改按 CPUI 字体测量，优先保障活动页。菜单定位改为对齐按钮，实测快速切换未保存圆点为关闭图标时点击可能漏掉，已保留同一点击区域并加拖动后点击的回归用例。验证资料见 [验证记录](./验证记录.md)。
5. Windows 上实际运行 pwsh -File tools/update-winc.ps1 -Build 核对官方 dev，另跑 pwsh -File tools/update-winc.ps1 -Path "$env:LOCALAPPDATA\Codex\TreeNotes-P0\winc-ui" -Build 验证离线编译与打包。保留该上游 Git 检出用于离线复核，另存 Clippy 在本机项目专用 rustup 下，未修改用户全局工具链。工具自测 25 个断言、根项目常规测试 30 项和 release 含性能用例 31 项均通过。第一次 Clippy 发现解引用、路径前缀条件和单字符追加等四个旧提示，等价清理后 cargo clippy --locked --offline --no-deps --all-targets -- -D warnings 与 cargo fmt --check --package qinote 通过。
6. 原有 dist/qinote.exe 0.1.0 仍有用户进程，未操作该进程和正式库，核对原 EXE 哈希未变。本次启动均指定隔离测试库。原生首次尝试取进程默认窗口时读到空标题，另一次关窗后又出现空标题句柄。改为枚举仅属于测试 PID 且标题包含 QiNote 的主窗口，按该句柄校验可见性后，关闭隐藏、重启唤回、会话文件与临时目录清理通过。在最终离线产物上复测通过。探测结束只终止本次测试实例，不能当作真实托盘菜单「退出」验收。入口与回退见 README。直接切换版本前先在旧程序整库备份并用 Ctrl+Q 退出。新版仍可读取旧库和会话。旧包保留在 dist/QiNote-0.1.0-win-x64.zip。未测试真实用户数据或实际降级。
7. 本机交付 dist/QiNote-0.2.0-win-x64/qinote.exe（11,947,008 字节）及 dist/QiNote-0.2.0-win-x64.zip（6,273,366 字节，SHA-256 为 29F6D411ED9B737506B6CA5A3BD3C2E2AB980E9F1E080570EA68DF6F27EF255D）。三轮单独测试后补入验证记录，使用已编译的同一 EXE 重打包，再按字节比较 ZIP 和目录的 40 个文件，确认未打入笔记。dist/QiNote-0.2.0-light.png、dark、menu、outline、switcher 是用隔离合成库生成的界面预览，QA 摘要见 dist/QiNote-0.2.0-tests.txt。性能存在波动，500 篇下 10 KiB 切换中位 14.09–15.02 ms，高于旧版单轮 9.65 ms。10 KiB 输入中位 3.24–3.41 ms。1 MiB 密集文档仍有明显停顿。后续需同机交叉基准、真实 IME 与跨屏复核，切勿把数值更新当成 Winc IDE 功能合并。项目仍无 Git 远端或部署服务器，按约定仅提交本地 master。交付后保留工具与离线源码缓存。
8. 实现与验证记录提交 5f88c5f。Git 工作树核对干净，未配置远端。测试实例的库、进程和 Winc 工具测试夹具已清理，只剩原有旧版程序。对项目外 %LOCALAPPDATA%\Codex\TreeNotes-P0\uiqa 中本轮生成的日志与离屏图按清单执行批量清理时，自动审核返回 blocked by policy，未提供更具体原因。复查保留 31 个文件共 1,614,871 字节，无库目录，不参与构建或交付。已另存交付所需的截图和脱敏测试摘要。

### 2026-12-30 · 数据位置咨询

核对运行实例的库选择方式、本机目录结构、src/app.rs、src/store.rs、src/files.rs 和 src/backup.rs。当前使用 %LOCALAPPDATA%\QiNote，库内正文与草稿在 library.sqlite 的 documents 表，截图与导入的附件在 assets，正文以相对路径引用。建议从「查看本地库」定位，使用「整库备份」获取一致副本。未读取笔记正文或图片内容，未改程序或数据。

用户追问正文能否直接以磁盘文件保存。复核库内读写、Markdown 导出及外部文件冲突保护。可考虑每篇已保存正文使用独立 UTF-8 Markdown 文件，同层保留 assets，标签关系和可恢复草稿由 SQLite 管理。现有导出只生成快照。此次仅讨论可行性，未实施存储改造或迁移。

### 2026-12-30 · 附件子目录方案讨论

用户希望 assets 下每篇笔记一层，比较跟随文件名改名与固定 ID。核对 src/store.rs 已有 ULID、src/files.rs 的扁平哈希路径，以及导出和备份。建议未来以 assets/<完整笔记ID>/<文件哈希>.<扩展名> 存放，软件提供打开本篇附件目录入口。保留旧路径读取，迁移前覆盖备份、导出、路径校验和跨笔记共享资源。当前未改程序、库或附件布局。

本机同卷临时目录用约 10 KiB 合成 Markdown 与 20 个附件路径做交替改名，每方案 6 组，每组预热 2 次、计时 12 次，计时后核对正文和每条路径。固定 ID 仅改 .md 文件名，中位 0.76 ms，P95 1.29 ms。标题目录另读正文、替换链接、临时写入并 fsync、改目录名和替换正文，中位 8.17 ms，P95 13.12 ms。测试限文件操作，未计应用界面、真实解析及数据库同步。已清理并确认临时目录不存在。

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
