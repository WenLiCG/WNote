# Quiet MD 有哪些做法值得 WNote 借鉴

2026-12-31 · 对照 WNote 0.4.3 `d8ea96c` 与 [Quiet MD 主线 2ee19b3](https://github.com/s1dashu/quiet-md/tree/2ee19b333c3fb1d7f69876f74d6823eafbe85c14)。静态阅读了两边的源码、相关测试和文档，并核对 Quiet 的发布页与公开问题。未运行 Quiet 或实测性能，未修改程序。下文的成本是相对判断，验收项是后续建议。

**建议下一版集中做三件事。** 搜到一组笔记后一次归类，搜到一段话后直接读到原文，滚动时大纲跟上阅读位置。三项都可以沿用现有窗口、Markdown 和本地索引。若只能做一项，先完成多选后的批量加标签。

| 优先级 | 用户能完成的事 | 相对成本 | 主要边界 |
| --- | --- | --- | --- |
| 第一批 | 多选后批量加标签 | 中 | 不改正文，不丢已有标签，不擅自提交草稿 |
| 第一批 | 搜索展示命中句，回车定位 | 中 | 一篇一行，多选顺序跟随显示顺序 |
| 第一批 | 阅读时大纲自动定位 | 小 | 滚动、打字和点击跳转不会争夺高亮 |
| 第二批 | 文内查找、模板、粘贴为表格 | 小至中 | 复用编辑器，保留原粘贴方式 |
| 第二批 | 冲突预览、随手记、库内链接 | 中 | 先定好草稿恢复和文件归属规则 |
| 单独评估 | 单篇历史、后台写入、附件使用情况 | 中至大 | 涉及磁盘、备份、隐私及故障恢复 |

## 第一批怎么做

### 1. 让多选能直接整理笔记

比如在“产线”分支搜索“变频器”，选中 8 篇故障记录，点一次“加标签”，选择“设备/变频器”。原有“夜班”“待复查”等归属保留，正文编辑位置不变。结果提示“已添加 6 篇，2 篇已有此标签”。

Quiet 用稳定 ID 管理勾选，进入批量模式才显示全选、退出、创建副本、移动和删除。它的 Shift 单击会切换勾选，批量模式下右键还可能把当前行加进选择。WNote 已有更符合当前需求的 Ctrl 点选、Shift 正反向连选，继续保留右键和拖动只作用一篇。借鉴它的操作入口和作用范围，把文件夹移动换成多标签归类。[选择集合](https://github.com/s1dashu/quiet-md/blob/2ee19b333c3fb1d7f69876f74d6823eafbe85c14/src/sidebar_batch.rs#L7-L36) · [鼠标行为](https://github.com/s1dashu/quiet-md/blob/2ee19b333c3fb1d7f69876f74d6823eafbe85c14/src/app/session/sidebar_view.rs#L229-L260) · [批量操作栏](https://github.com/s1dashu/quiet-md/blob/2ee19b333c3fb1d7f69876f74d6823eafbe85c14/src/sidebar_tree/footer.rs#L79-L86) · [全选和退出](https://github.com/s1dashu/quiet-md/blob/2ee19b333c3fb1d7f69876f74d6823eafbe85c14/src/sidebar_tree/footer.rs#L146-L172)

- 在现有计数旁显示“已选 8 篇　加标签　取消”。只有列表拥有焦点时才接管 Ctrl+A 和 Esc。切换范围或查询后，不能把隐藏的旧选择悄悄带入操作。
- 确认时按当前显示顺序固定笔记 ID，写入前复核库、修订号、回收站和冲突状态。先处理活动草稿，再用一个事务更新标签，最后刷新一次。沿用单篇规则，有草稿的更新草稿归属，无草稿的更新保存版归属。保留版本检查和当前编辑器状态同步。避免循环调用每篇都会加载、保存、刷新的 [add_to](./src/app.rs#L641-L665)。[标签与草稿结构](./src/store.rs#L49-L64)
- 回归用例包括列表滚动跨屏选择、分支去重、搜索结果换序、活动草稿、重复标签和第 8 篇写入失败。失败后不得只改前 7 篇。下一步可做“导出所选”，默认仅导出保存版和对应附件，明确提示有几篇草稿未包含。批量删除留到能提供撤销和数量确认时再做。

### 2. 搜索结果直接带到那一句

例如搜索“E37”，结果标题下显示“……复位后仍报 E37，检查编码器……”。↑↓ 选笔记，Enter 打开并选中 E37，F3 在本篇继续找。只匹配标题时恢复上次阅读位置。搜索框为空时可列当前范围内最近访问的笔记，复用[本次浏览记录](./src/app/ui/document.rs#L42-L55)，先不额外保存浏览历史。

Quiet 把标题命中排在正文前面，能列出同一篇的多处命中，打开时带上搜索词、行和出现次序。WNote 的搜索结果还承担多选，所以建议每篇只出现一次，默认显示首处片段，更多命中在篇内浏览。[排序与结果](https://github.com/s1dashu/quiet-md/blob/2ee19b333c3fb1d7f69876f74d6823eafbe85c14/src/search.rs#L562-L601) · [最近访问](https://github.com/s1dashu/quiet-md/blob/2ee19b333c3fb1d7f69876f74d6823eafbe85c14/src/search/dialog.rs#L247-L255) · [定位依据](https://github.com/s1dashu/quiet-md/blob/2ee19b333c3fb1d7f69876f74d6823eafbe85c14/src/app/session/search.rs#L15-L35)

目前 [Store::search](./src/store.rs#L515-L538) 找到字节位置后只返回 ID，[后台线程](./src/app.rs#L151-L202) 又将结果转为 HashSet，[侧栏](./src/app/ui/sidebar.rs#L391-L406) 按原列表过滤。**只改 SQL 排序不会改变显示顺序。** 建议后台返回按 ID 索引的命中信息，侧栏在原范围内稳定地把标题命中排前，保留组内原顺序。片段限长，避免复制整篇正文，沿用旧查询结果失效机制。

验收时覆盖中文、表情、CRLF、重复词、组合标签、未保存草稿和外部重载。打开后在当前编辑器文本里复核命中，失配则重新查找或提示，避免用磁盘字节位置直接选取已变化的正文。保留默认区分大小写的字面匹配。[拼音首字母和混拼](https://github.com/s1dashu/quiet-md/blob/2ee19b333c3fb1d7f69876f74d6823eafbe85c14/crates/core/src/spell.rs#L1-L12)适合中文标题，等实测词库体积、多音字和误命中后再评估。

### 3. 大纲跟着读者走

[WNote 大纲](./src/app/ui/sidebar.rs#L592-L605) 只看光标。光标留在第一节，用滚轮读到第四节时，右侧大纲仍可能高亮第一节。Quiet 区分滚动和光标移动。WNote 已经有 [reading_at()](./third_party/antheia/crates/antheia-view/src/api.rs#L173-L183)，它读视口上方约 20% 的位置，并考虑平滑跳转终点。滚动用阅读位置，打字用光标，点击标题时保持目标高亮。只更新活动行，不因滚动重复解析全文。验收时再检查文末短章节、切换标签页和缩放。[Quiet 大纲实现](https://github.com/s1dashu/quiet-md/blob/2ee19b333c3fb1d7f69876f74d6823eafbe85c14/src/editor/catalogue.rs#L535-L585)

## 第二批按使用场景选

| 场景 | 可以借鉴的细节 | WNote 建议 |
| --- | --- | --- |
| 长文查找 | Quiet 支持[选区预填](https://github.com/s1dashu/quiet-md/blob/2ee19b333c3fb1d7f69876f74d6823eafbe85c14/src/editor/find.rs#L79-L102)、[双向跳转](https://github.com/s1dashu/quiet-md/blob/2ee19b333c3fb1d7f69876f74d6823eafbe85c14/src/editor/find.rs#L225-L255) | Ctrl+F 带入短选区，显示“3/17”，Shift+F3 找上一处。用现有 [set_highlights](./third_party/antheia/crates/antheia-view/src/api.rs#L192-L196) 高亮。按页、载入版本、编辑代次及关键词缓存，替代[每次 F3 都取全文](./src/app.rs#L465-L483)。 |
| 点检、会议、交接 | Quiet 用[普通笔记做模板](https://github.com/s1dashu/quiet-md/blob/2ee19b333c3fb1d7f69876f74d6823eafbe85c14/src/templates.rs#L1-L5)，有[日期、时间、标题等占位符](https://github.com/s1dashu/quiet-md/blob/2ee19b333c3fb1d7f69876f74d6823eafbe85c14/crates/core/src/template.rs#L1-L9) | 把一篇普通笔记标为模板，从保存版创建副本。例如“{{日期}} 早班交接”下预放“故障现象、已做处理、待跟进”。先做纯文本，未知占位符原样保留，不执行脚本，不修改模板。 |
| 从 Excel、WPS 复制数据 | 剪贴板可能同时有图片、HTML 和带制表符的文本。Quiet 会[判断类型并解析带引号的多行单元格](https://github.com/s1dashu/quiet-md/blob/2ee19b333c3fb1d7f69876f74d6823eafbe85c14/crates/core/src/paste.rs#L2681-L2756)，写入表格前[检查目标区域](https://github.com/s1dashu/quiet-md/blob/2ee19b333c3fb1d7f69876f74d6823eafbe85c14/crates/core/src/editor/table_ops.rs#L241-L300) | 目前库内[粘贴优先取图](./src/app/ui.rs#L131-L143)。增加显式“粘贴为 Markdown 表格”，保留原有图片、纯文本路径。保留 001、空列、竖线和换行。先插入新表，列数异常则提示。已有[表格粘贴逻辑](./third_party/antheia/crates/antheia-engine/src/table_paste.rs#L48-L70)简单切行拆列，直接接入有截断风险。 |
| 快速记录 | Quiet [空卡片有内容后才建文件](https://github.com/s1dashu/quiet-md/blob/2ee19b333c3fb1d7f69876f74d6823eafbe85c14/src/card_wall/writing.rs#L105-L132)，[收起时按首行命名一次](https://github.com/s1dashu/quiet-md/blob/2ee19b333c3fb1d7f69876f74d6823eafbe85c14/src/card_wall/writing.rs#L216-L231)。另一个[全局热键入口](https://github.com/s1dashu/quiet-md/blob/2ee19b333c3fb1d7f69876f74d6823eafbe85c14/src/app/quick_note.rs#L158-L177)限 macOS | 保留 [Ctrl+N 的标题流程](./src/app.rs#L614-L628)，新建菜单或托盘加“随手记”。直接输入，空白取消不留文件。首次 Ctrl+S 用首个非空行建议标题，纯图片用时间。要先解决临时草稿重启恢复、图片归属和同名避让，不照搬自动写正式文件。 |
| 串联相关笔记 | Quiet 支持[点击时解析文件名、别名和重名](https://github.com/s1dashu/quiet-md/blob/2ee19b333c3fb1d7f69876f74d6823eafbe85c14/src/app/local_files.rs#L163-L227)，另有[按 ID 引用笔记](https://github.com/s1dashu/quiet-md/blob/2ee19b333c3fb1d7f69876f74d6823eafbe85c14/src/editor/links.rs#L262-L319) | 先在[现有链接入口](./src/app/ui/document.rs#L382-L393)打开当前库已索引的相对 Markdown 链接，如 `[排查步骤](./E37.md)`，Alt+← 返回。越界、失效和歧义时提示，不猜目标，不自动改写全库。改名和导出规则定好再做反向链接。 |
| 阅读与摘录 | Quiet 的[阅读模式](https://github.com/s1dashu/quiet-md/blob/2ee19b333c3fb1d7f69876f74d6823eafbe85c14/src/editor/reading.rs#L1-L8)保留选取和复制，[阅读位置](https://github.com/s1dashu/quiet-md/blob/2ee19b333c3fb1d7f69876f74d6823eafbe85c14/src/restore.rs#L1-L14)停稳后再记 | 可复用只读状态减少误触。滚动后仅记录变化的位置，避免频繁写入包含外部文档草稿的整份会话。阅读模式只防误编辑，不承担访问控制。 |

## 数据保护和性能上更值得学的机制

**先让用户看见冲突。** [WNote 现有对话框](./src/app/ui/panels.rs#L247-L265)可以保留两份、丢弃草稿或稍后处理。建议先增加“查看差异”，并排或逐段显示磁盘版和草稿，能复制一段，确认前再核对磁盘摘要。Quiet 的[冲突栏](https://github.com/s1dashu/quiet-md/blob/2ee19b333c3fb1d7f69876f74d6823eafbe85c14/src/editor/conflict_bar.rs#L1-L43)面向同步场景，可借用交互。其[自动合并](https://github.com/s1dashu/quiet-md/blob/2ee19b333c3fb1d7f69876f74d6823eafbe85c14/crates/core/src/merge_file.rs#L36-L70)涉及解析和重新输出，WNote 要保留 Markdown 原文格式，首版继续让用户决定。

**单篇历史比整库回滚更适合救回一段误删的文字。** Quiet 的[常规历史](https://github.com/s1dashu/quiet-md/blob/2ee19b333c3fb1d7f69876f74d6823eafbe85c14/crates/core/src/versions.rs#L10-L16)默认每篇 20 份，自动快照至少间隔 5 分钟，[相同内容去重](https://github.com/s1dashu/quiet-md/blob/2ee19b333c3fb1d7f69876f74d6823eafbe85c14/crates/core/src/versions.rs#L143-L163)，可以[预览](https://github.com/s1dashu/quiet-md/blob/2ee19b333c3fb1d7f69876f74d6823eafbe85c14/src/history/versions.rs#L88-L117)或[创建副本](https://github.com/s1dashu/quiet-md/blob/2ee19b333c3fb1d7f69876f74d6823eafbe85c14/src/app/versions.rs#L160-L174)。这些参数只作参考。WNote 要在[正式保存](./src/store.rs#L383-L416)、[重载](./src/store/markdown.rs#L539-L547)、[目录同步](./src/store/sync.rs#L579-L588)替换旧正文前统一处理，按笔记 ID 保存旧内容，设置单篇和全库上限。停笔 650 毫秒的草稿不逐次归档。先只读预览和恢复为副本。上线前明确历史能否随备份带走、永久删除是否清除旧内容、附件缺失如何显示。历史不能代替独立备份。

**区分“谁正在使用附件”和“附件能否删除”。** Quiet 的[附件引用查询](https://github.com/s1dashu/quiet-md/blob/2ee19b333c3fb1d7f69876f74d6823eafbe85c14/crates/core/src/asset_users.rs#L1-L5)将这两个判断分开。WNote 可先做按需检查，列出占用空间、引用笔记和失效链接。草稿、回收站、暂不可用的文件及未来版本历史都可能需要附件。查不到当前引用时仍保留原文件。

**只在监听有缺口时补查。** Quiet 根据[窗口可见性、监听覆盖和忙碌状态](https://github.com/s1dashu/quiet-md/blob/2ee19b333c3fb1d7f69876f74d6823eafbe85c14/src/app/disk_poll.rs#L115-L140)调整间隔。WNote 的[监听线程](./src/app/monitor.rs#L62-L90)在失效后依赖手动刷新，[扫描器](./src/store/sync.rs#L718-L725)会跳过被占用的文件。建议先对已知占用路径延迟重试，监听失效后逐步延长重连间隔，保留 F5。用“外部应用占用后释放且没有新通知”验证，不增加常驻全库轮询。

**后台写入最关键的是确认保存了哪一版。** Quiet 的[界面注释](https://github.com/s1dashu/quiet-md/blob/2ee19b333c3fb1d7f69876f74d6823eafbe85c14/src/app/autosave.rs#L10-L14)与[实际调度](https://github.com/s1dashu/quiet-md/blob/2ee19b333c3fb1d7f69876f74d6823eafbe85c14/src/app.rs#L2308-L2327)、[存储条件](https://github.com/s1dashu/quiet-md/blob/2ee19b333c3fb1d7f69876f74d6823eafbe85c14/crates/core/src/store/save_job.rs#L235-L261)和[Markdown 测试](https://github.com/s1dashu/quiet-md/blob/2ee19b333c3fb1d7f69876f74d6823eafbe85c14/crates/core/src/store/save_job.rs#L652-L700)存在差异。符合条件且有可核对基线的库内 Markdown 也能后台保存。[任务完成时](https://github.com/s1dashu/quiet-md/blob/2ee19b333c3fb1d7f69876f74d6823eafbe85c14/src/app/autosave.rs#L153-L176)还要核对笔记、编辑器和编辑代次。WNote 先分段测量[草稿写入、会话保存和列表刷新](./src/app.rs#L421-L462)。确认有卡顿再考虑一次只写一个草稿，期间合并后续请求。旧任务完成不能清除新改动标记，Ctrl+S、切库和退出前要收妥在途任务，继续由用户主动保存正式文件。

## 保持轻量的取舍

- **保留 WNote 的基本约定。** 标准 Markdown、同一篇可归属多条标签路径、草稿与正式文件分离、不主动联网。Quiet 的[文件夹、DocxXML、白板、数据库和多平台工具](https://github.com/s1dashu/quiet-md/blob/2ee19b333c3fb1d7f69876f74d6823eafbe85c14/README.zh-CN.md#L51-L94)服务于更宽的场景。现阶段不引入第二套编辑内核、云同步、AI 接入或[匿名统计](https://github.com/s1dashu/quiet-md/blob/2ee19b333c3fb1d7f69876f74d6823eafbe85c14/src/usage.rs#L1-L14)。先把现有操作做完整。
- **把显示上限和实际操作范围分开。** Quiet 的[查找上限](https://github.com/s1dashu/quiet-md/blob/2ee19b333c3fb1d7f69876f74d6823eafbe85c14/crates/core/src/editor/find.rs#L10-L11)为 10,000 处，[截断后的结果](https://github.com/s1dashu/quiet-md/blob/2ee19b333c3fb1d7f69876f74d6823eafbe85c14/src/editor/find.rs#L208-L222)也会交给[全部替换](https://github.com/s1dashu/quiet-md/blob/2ee19b333c3fb1d7f69876f74d6823eafbe85c14/src/editor/find.rs#L329-L347)。从代码看存在只处理部分命中的风险，未运行复现。WNote 如果以后做替换，高亮可限量，全部替换应独立遍历或明确阻止，并用 10,001 处命中验证。
- **用同一台 Windows 电脑做前后比较。** [Quiet v0.2.19](https://github.com/s1dashu/quiet-md/releases/tag/v0.2.19) Windows x64 便携 ZIP 为 44,518,634 字节，WNote 0.4.3 本地 ZIP 为 6,727,211 字节。打包内容不同，只能说明下载体积。主线搜索、保存等文件与该发行版有差异。Quiet 的[百万字符基准](https://github.com/s1dashu/quiet-md/blob/2ee19b333c3fb1d7f69876f74d6823eafbe85c14/docs/PERFORMANCE.md#L9-L38)来自 macOS，不能据此判断 Windows 上谁更快。
- **用真实操作约束性能。** 扩展 [WNote 现有采样](./src/app/tests.rs#L229-L290)，固定发行构建、硬件和数据，分别测 500 篇与 1 万篇下搜索首屏和批量加标签耗时、长文开关大纲时输入与滚动的 P95、空闲内存和 ZIP 增量。补测保存期间继续输入、立刻切库或退出。Quiet 用户反馈的 [Windows 新建卡片输入卡顿](https://github.com/s1dashu/quiet-md/issues/1045)、[大库变慢](https://github.com/s1dashu/quiet-md/issues/1042)、[改名后图片失效](https://github.com/s1dashu/quiet-md/issues/1040)可用作回归场景，尚未独立复现。

本次只借鉴交互和处理思路，没有引入第三方代码或依赖。若后续直接复用代码，按 [Quiet 的 MIT 许可](https://github.com/s1dashu/quiet-md/blob/2ee19b333c3fb1d7f69876f74d6823eafbe85c14/LICENSE#L1-L21)保留声明并复核相关依赖。
