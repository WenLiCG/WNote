# WNote · 第三方软件声明

WNote（原栖页 QiNote）使用以下开源组件。本文件说明来源、改动与随包材料，不指定 WNote 自有代码的许可。产品图标采用本项目生成的蓝白 W 折页稿。上游项目名称仅用于署名和说明来源。

## 可选网页和同步服务

Windows 版使用现有 windows-sys 接口访问系统 WinHTTP 和 DPAPI。云部署另使用 React、CodeMirror 6、Dexie、Lucide、react-markdown、remark-gfm、diff、marked 及 Cloudflare Workers 工具链。网页依赖与版本见 package.json 和 package-lock.json，各软件包的许可和版权声明随相应 npm 包提供。它们不打入 Windows 可执行文件。

## 界面参考

WNote 从 0.2 起的窗口布局、标签页与状态栏参考 [Winc 0.4.0 的工作区](https://github.com/DEEIX-AI/winc/tree/74505b3f9768c1325d2309ea5597ac07cb7b75ad/crates/winc-app/src/view/workspace)。该版本的 [NOTICE](https://github.com/DEEIX-AI/winc/blob/74505b3f9768c1325d2309ea5597ac07cb7b75ad/NOTICE) 与 GPL-3.0-or-later 许可适用于相应的上游代码。界面由 WNote 用 CPUI 实现，更新工具从 [winc-theme](https://github.com/DEEIX-AI/winc/tree/74505b3f9768c1325d2309ea5597ac07cb7b75ad/crates/winc-theme/src) 读取尺寸与颜色数值。具体参数来源提交见应用菜单「关于 WNote」与源码 src/winc/generated.rs。未打包本次参考的 IDE 工作区实现、商标资源或图标。下表中的旧版 Winc 组件另有独立版本与许可。将来如引入新版实现，发布前需重新核对许可与分发要求。

## 编辑组件

| 来源 | 本版使用范围 | 许可与随附材料 |
| --- | --- | --- |
| [Antheia-MD 0.3.1](https://github.com/zzhlunark/antheia/tree/aa355bb38efc5c689360332edb6a7bf330aabb7a) · Copyright 2026 zzhlunark and Antheia-MD contributors | 文本、解析、排版、编辑视图、主题、文件读写与媒体接口 | Apache-2.0 · `antheia/LICENSE`、`NOTICE`、原版 `THIRD-PARTY-NOTICES.html` |
| [Winc](https://github.com/DEEIX-AI/winc/tree/d92e169e1ad59ee0512ce444d9adfd29a1ac541d) · Copyright 2026 Chenyme and DEEIX AI | Antheia 随附的 winc-core、winc-emoji、winc-syntax 及其移植代码 | 该提交的 Apache-2.0 · `antheia/vendor/WINC-LICENSE`、`WINC-NOTICE`、`UPSTREAM.md` |
| [CPUI 0.4.3](https://github.com/DEEIX-AI/cpui/tree/1ae45c625a4f63c00e7c4814a406711393dda7bc) · Copyright 2026 Chenyme and DEEIX AI | Antheia 随附的 cpui、cpui-render、cpui-icons。渲染层部分源自旧版 Winc | Apache-2.0 · `antheia/vendor/cpui/` 下的 LICENSE、NOTICE、UPSTREAM.md、PATCH.md |

上游原始声明完整保留，可能提及其他系统、测试字体、原版应用资源和未采用的依赖。当前版本未打包 Antheia 应用、其字标、应用图标组、CPUI 测试字体、Winc 终端程序或 Inkstone 代码。实际 Cargo 依赖以本包的 `packages.tsv` 为准。

### WNote 以原名 QiNote 所作的修改 · 2026-12-30

以下路径相对于 `third_party/antheia/`。上游已对旧 Winc 和 CPUI 做过的适配见其原始 UPSTREAM.md 和 PATCH.md。QiNote 的修改另以 `Modified by QiNote` 标识。

- `Cargo.toml` 保留离线编辑所需的工作区子集。省略上游应用和无关资产。
- `crates/antheia-media/{Cargo.toml,src/lib.rs,src/decode.rs}` 限制本地位图解码范围与资源用量，移除联网取图、SVG 和外部打开处理。
- `crates/antheia-engine/src/{images.rs,tests/media.rs}` 限制图片来源为本地相对路径并调整测试。
- `crates/antheia-view/src/images.rs` 共享延迟启动的图像线程，限制视口附近的预览缓存。
- `vendor/cpui/cpui/Cargo.toml` 移除未随附的国际化示例声明。

### WNote 的修改 · 2026-12-31

以下路径相对于 `third_party/antheia/`。改动处以 `Modified by WNote` 标识。

- `crates/antheia-engine/src/layout.rs` 直接按 Rope 行读取空行，省去重复字节和字符位置换算，单行块略过多余的空白判断。
- `crates/antheia-engine/src/stops.rs` 对以字母或汉字开头的长正文行，判定光标落点时仅读取行首。列表、引用、表格和源码保留原规则。
- `crates/antheia-engine/src/{engine,ime}.rs` 和 `crates/antheia-text/src/{buffer,history,lib}.rs` 记录输入法组字前的选区、段落和历史位置。取消时还原，提交后可以一次撤销。
- `crates/antheia-view/src/view.rs` 和 `vendor/cpui/cpui/src/{input,app/view}.rs` 保持同一帧中输入、粘贴和编辑快捷键的顺序。Ctrl+F 移交焦点前先处理正文输入，后续查找词交给查找框。
- `crates/antheia-engine/src/selection.rs` 和 `crates/antheia-view/src/view.rs` 按可见文字段批量绘制查找高亮，避免逐个命中重复计算整段选区。查找条的选区预填、计数和双向导航参考 [Quiet MD](https://github.com/s1dashu/quiet-md/blob/2ee19b333c3fb1d7f69876f74d6823eafbe85c14/src/editor/find.rs) 的交互，由 WNote 用 CPUI 独立实现，未引入 Quiet 的代码或依赖。

### WNote 的修改 · 2027-01-01

以下路径相对于 `third_party/antheia/`。改动处以 `Modified by WNote` 标识。

- `crates/antheia-view` 和 `crates/antheia-media` 在各自的 `Cargo.toml` 与 `src/lib.rs` 添加默认开启的 `image-crop` 功能。前者的 `src/{editor,keys,mouse,view}.rs` 同步控制裁剪状态、输入和绘制。上游裁剪实现保留。WNote 没有裁剪命令，根项目关闭该默认功能，避免链接裁剪另存调用的通用图像编码器。PNG、JPEG、GIF、WebP、BMP 预览及 CPUI 的剪贴板 PNG 编码保持可用。
- 桌面宿主 `src/editor.rs` 使用 Antheia 现有的 `body_width = 1.0`，正文随编辑区宽度换行，沿用组件左右内距。
- `vendor/cpui/cpui/src/platform/windows/file_dialog.rs` 改用系统 `IFileOpenDialog` 的 [FOS_PICKFOLDERS](https://learn.microsoft.com/windows/win32/api/shobjidl_core/ne-shobjidl_core-_fileopendialogoptions) 模式选择目录，沿用异步回调、标题和初始目录。文件打开、多选和另存沿用原实现。
- `vendor/cpui/cpui/src/ui/text_input/editor.rs` 禁止从密码框复制明文和通过撤销历史恢复密码，保留粘贴能力。

## 发行包中的许可材料

- `packages.tsv` 按包名和版本列出 Windows x64 GNU 目标默认功能的 Cargo 普通依赖，保留清单的许可表达式和对应文档位置。此范围包含普通依赖边引入的过程宏，排除仅用于构建、测试或其他平台的依赖。它描述依赖关系，不能证明链接器最终保留了哪些函数。
- `crates.txt` 可按包名和版本查找 crates.io 包附带的原文。额外保留了 SQLite 自带的版权声明、tracing-core 内含 spin 的 MIT 许可、color_quant 的 NeuQuant 声明、image 的 JPEG 说明等。**This software is based in part on the work of the Independent JPEG Group.**
- [gemoji](https://github.com/github/gemoji) 短码表使用 MIT 许可，见 `antheia/THIRD-PARTY-NOTICES.html` 的 “gemoji names” 一节。[pinyin-data 0.13.0](https://github.com/mozillazg/pinyin-data/blob/v0.13.0/LICENSE) 和 pinyin 的 MIT 声明相同，见 `crates.txt` 中的 pinyin 条目。
- Rust 标准库的版权说明和许可见 `rust/`。分发用运行时相关的 LLVM、MinGW-w64 与 winpthreads 声明见 `llvm-mingw/`。编译器和构建工具本身不随程序分发。

## 离线重建清单

构建机使用与目标程序相同的 Cargo 缓存、Rust 工具链和 LLVM-MinGW 目录。仓库根目录在 PowerShell 7 中执行 `./tools/licenses.ps1 -LlvmMingw <LLVM-MinGW 根目录>`。脚本读取 Cargo.lock 与本地缓存，生成 `dist/licenses/` 并回读校验，保留本文件。分发时请将整个目录与程序一同提供。更新依赖、编译工具链或功能开关时，要复核源内声明及本地补丁并重新生成。

## AccessKit 附录

四个 AccessKit 包的 crates.io 归档未附仓库根许可文件。对应提交为 [f302622](https://github.com/AccessKit/accesskit/tree/f3026222559c7f5f46d8f25cb7404de68eb149f0)。采用该版本提供的 [Apache-2.0](https://github.com/AccessKit/accesskit/blob/f3026222559c7f5f46d8f25cb7404de68eb149f0/LICENSE-APACHE)，完整条款见 `antheia/LICENSE`。下列 MIT 选项仅适用于声明允许该选项的部分。原始文件中 AccessKit、kurbo 和 Chromium 的版权行一并收录在 `crates.txt`。

### [AccessKit LICENSE-MIT](https://github.com/AccessKit/accesskit/blob/f3026222559c7f5f46d8f25cb7404de68eb149f0/LICENSE-MIT)

```text
Permission is hereby granted, free of charge, to any
person obtaining a copy of this software and associated
documentation files (the "Software"), to deal in the
Software without restriction, including without
limitation the rights to use, copy, modify, merge,
publish, distribute, sublicense, and/or sell copies of
the Software, and to permit persons to whom the Software
is furnished to do so, subject to the following
conditions:

The above copyright notice and this permission notice
shall be included in all copies or substantial portions
of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF
ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED
TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A
PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT
SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION
OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR
IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
DEALINGS IN THE SOFTWARE.
```

### [AccessKit LICENSE.chromium](https://github.com/AccessKit/accesskit/blob/f3026222559c7f5f46d8f25cb7404de68eb149f0/LICENSE.chromium)

```text
// Copyright 2015 The Chromium Authors. All rights reserved.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are
// met:
//
//    * Redistributions of source code must retain the above copyright
// notice, this list of conditions and the following disclaimer.
//    * Redistributions in binary form must reproduce the above
// copyright notice, this list of conditions and the following disclaimer
// in the documentation and/or other materials provided with the
// distribution.
//    * Neither the name of Google Inc. nor the names of its
// contributors may be used to endorse or promote products derived from
// this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
// "AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
// LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
// A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT
// OWNER OR CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL,
// SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT
// LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE,
// DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
// THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
// (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
// OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```
