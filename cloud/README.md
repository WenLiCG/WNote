# WNote 0.7 在线同步使用说明

[![Deploy to Cloudflare](https://deploy.workers.cloudflare.com/button)](https://deploy.workers.cloudflare.com/?url=https://github.com/WenLiCG/WNote)

每次部署提供一个私有个人库。Worker 同时提供网页和 `/v2` 接口，SQLite Durable Object 保存授权、版本、树、操作回执与游标，私有 R2 桶按数据集存储正文和附件。网页静态资源可以公开下载，读写笔记必须登录或使用已经授权的设备。没有端到端加密。只连接你信任的服务，不要把访问密钥或 Cloudflare 管理凭据提交到 Git。

## 部署和升级

1. 确认 Cloudflare 账户具备 Workers、SQLite Durable Objects 和 R2 的使用权限，检查已有资源与费用。点击按钮，选择自己的 Git 账户和目标仓库。选择独立的 Worker、R2 桶，默认名称为 `wnote` 与 `wnote-objects`。请勿覆盖同名应用或复用陌生存储桶。无需创建 D1、手工执行建表 SQL 或在 GitHub 中填写管理令牌。
2. 输入自己生成并妥善保管的强随机 `OWNER_KEY`，至少 32 个字符，建议密码管理器生成 64 位十六进制字符串。应当作为 Worker Secret 保存。若设置页没有提示，在 Cloudflare 的 Worker 设置中添加机密并重新部署。若输入不足，服务拒绝数据请求。不要使用示例值。
3. 构建使用根目录 `package-lock.json`、Node 22.13+ 或 24 及 `wrangler.jsonc`。部署命令用 `npx wrangler deploy`，Wrangler 自带的项目构建步骤会调用 `npm run build`。若无静态目录，先手动运行一次构建。部署后打开分配的 HTTPS 地址登录。输入密码前先核对完整域名。
4. 初始账户 `admin` 使用部署时设置的 `OWNER_KEY` 作为密码。升级用户可以沿用原网页访问密钥。请先从网页「账户与设备」改密，再在 Windows 版「在线同步」填写网址和相同的账户、密码。核对笔记库后确认启用同步。升级不会清空原库，已有授权在有效期内可继续使用。旧版新申请配对已停用。
5. 升级前核对当前部署版本，备份数据，保留原命名空间、DO 类名及桶绑定。可选 `PUBLIC_ORIGIN` 限定 API 的唯一源，填写完整 HTTPS 源，不带结尾斜杠。可选 `READ_ONLY=true` 暂停笔记写入。使用自定义变量时注意 Wrangler 重部署的配置来源。切换域名前必须先同步或导出未发数据，浏览器不会跨域迁移 IndexedDB。桌面有服务地址和库标识保护，不要直接把现有库指向另一服务。
6. 使用官方[部署按钮说明](https://developers.cloudflare.com/workers/platform/deploy-buttons/)核对平台行为。此处选用 Wrangler 配置，以便按钮设置阶段读取 `.dev.vars.example` 并提示配置 Secret。静态资源和部署可产生请求与存储开销。请检查 [R2 计费](https://developers.cloudflare.com/r2/pricing/)及 [DO 计费](https://developers.cloudflare.com/durable-objects/platform/pricing/)。

## 操作和边界

- 每个部署只有一个个人账户。用户名区分大小写，去掉两端空白后为 1 至 64 个字符。修改账户须核对当前密码并设置 11 至 256 个字符的新密码，按 Unicode 码点计数。密码保留首尾空格，不能全为空白，不能与当前或初始密码相同。确认后，当前网页会话保留，其他网页会话和全部 Windows 授权失效。更名前先同步或备份所有设备。已有副本不会被远程擦除。
- 网页使用 12 小时的会话。登录后若提示会话未生效，请检查是否允许本站 Cookie。桌面用 Windows DPAPI 保存独立设备凭据，授权有效期为 180 天，不保存登录密码。取消启用会尝试撤销刚签发的授权。断网期间取消或更换电脑后，请从网页检查并撤销不再使用的设备。授权过期后在原库重新登录，切勿将待发版本发送到其他库。
- 服务通过 HTTPS 接收凭据，以部署机密做 HMAC 预处理。新设置的密码使用独立随机盐与 scrypt（N=16384、r=8、p=5），通过 Worker 的 `nodejs_compat` 调用平台内置实现。接口及参数参考 [Workers Node.js Crypto](https://developers.cloudflare.com/workers/runtime-apis/nodejs/crypto/) 和 [OWASP 密码存储指南](https://cheatsheetseries.owasp.org/cheatsheets/Password_Storage_Cheat_Sheet.html#scrypt)。同一 IP 的网页与桌面共享每分钟 8 次失败或未完成的尝试额度。登录成功会清除本次计数。
- 旧版已改密的账户仍按原 PBKDF2-HMAC-SHA256 参数验证，需要运行环境支持原有迭代次数。部署后可由已登录的库主使用同源会话及 CSRF 请求头向 `POST /v2/account/check` 提交空 JSON 对象。此检查使用随机数据，不改动账号。新密码需要 `scrypt` 返回 `ok`。若旧运行环境不支持 scrypt，改密后不要直接回退到旧代码。需要找回访问时，可按下方步骤轮换部署机密。
- 忘记密码时，部署者可将 Worker Secret `OWNER_KEY` 换为全新的高强度随机值，恢复到 `admin` 和新的初始密码。旧会话与设备失效，库及历史保留。不要复用历史机密。如果必须回退到 0.6.0，注意旧服务只认部署密钥，忽略新版设置的密码。先暂停同步并轮换机密，再按旧版流程重新授权。

- 桌面启用前先用菜单中的「整库备份」，重要库建议先复制到独立目录测试。启用时把该库从格式 2 升至 3，旧版不能继续打开写入。未开启的库格式保持不变。桌面本地工作方式、Markdown 路径与回收站保留。云端不会导入原库中不存在的历史版本。
- 首次同步会发送当前保存版、回收状态、直接标签及祖先和受管附件，排除未改过的入门示例、草稿和原有未使用的空标签。两个不同 ID 的同名笔记保持独立。同名新分类可能以本机后缀避开碰撞。无法确认的标签或文件冲突会保留本地数据并提示处理。
- 桌面后台按顺序发送待发保存点。网络失败可等待重试或手动同步。通过「暂停自动同步」停止收发，继续记录本地修改。窗口关闭到托盘后不依赖后台一定运行，重要笔记请在退出前观察同步完成。屏幕上的「已保存」只代表本机保存。
- 网页适用于可信设备。浏览器使用 IndexedDB 作为工作副本，即使未勾选离线打开也会在登录期间写入本机。退出前先发完所有待发版本，处理草稿并退出登录。可缓存应用壳，私有 API 不进入通用离线缓存。已打开且缓存的正文支持断网使用，搜索正文受本机缓存和摘要范围限制。页面首次加载、未下载的历史和附件需要联网。浏览器存储可能被清除，未发内容需单独保全。升级网页时保存后关闭此站所有标签页再打开。
- 在网页版新建笔记后用 Ctrl/⌘+S 明确保存。支持文内查找、标签树、图片及常用附件、Ctrl/⌘ 和 Shift 选择、批量打标与回收还原。手机可从列表进入编辑，使用浏览器提供的安装或添加到主屏幕命令。Mac 当前通过网页访问。
- 历史按单篇修订显示。恢复正文和对应附件保留当前标题、标签及回收状态。连同标题和标签恢复时核对当前树版本，历史中已失效的标签不会自动建回。另存副本不修改原笔记。先处理草稿和待发修改。两端并发写同篇时保留本机版本，要求用户处理冲突，避免按时间直接覆盖。
- 同步按对象散列复用字节。正文最多 32 MiB、单附件最多 64 MiB，仍受账户 CPU、存储及网络限制。大文件解析在免费计划上可能提前失败。不要直接删除桶中的文件。首版在线历史持续追加，未实现自动清理、完整云端异地灾备或账户费用硬上限。定期监控用量、导出 Markdown、备份本机库。本机整库备份不等于云端全部历史。
- 回退时在桌面暂停同步，保留格式 3 库和未发修改。需要使用旧版时，在独立目录打开升级前备份，手动核对并迁入新增修改。回滚 Worker 代码不会自动回滚 DO、R2 或客户端数据库。

## 本地复现

在仓库根目录执行。使用独立的本机随机测试密钥，在本机忽略的 `.dev.vars` 中配置 `OWNER_KEY`，不要使用线上密钥。测试脚本自行生成临时值，无需登录 Cloudflare。开发服务仅监听本机。

```sh
npm ci
npm run check
npm run build
npm test
node cloud/test/browser.mjs
node cloud/web/browser.mjs
node cloud/test/resilience.mjs
npx wrangler deploy --dry-run
npm run dev
```

浏览器场景使用本机安装的 Chrome 与 Edge。测试使用 Miniflare 的临时 DO 和 R2。Windows 构建流程见[主说明](../README.md)。在 Windows 测试环境运行 `cargo test --locked --offline --no-run`，将输出的测试程序完整路径传给 `node cloud/test/desktop.mjs "<测试程序路径>"`。脚本使用随机本机端口和隔离笔记库，不读取真实设备配置。该集成用例默认不随普通 Rust 测试运行。

在上一条双库联测命令末尾追加 `--browser`，会用 Chrome 和桌面端以同一临时账户登录，打开桌面笔记并恢复离线中间版本，下载附件后核对两份 Windows 库。先执行 `npm run build`。可指定 `WNOTE_BROWSER=msedge` 切换浏览器。运行 `npm run test:web` 可一次构建并执行五份独立网页脚本，包含改密、旧凭据失效、会话未生效、存储配额不足、其他窗口有新编辑、离线回拨系统时钟等场景。

草稿写入失败时请保持当前编辑器打开，先导出 Markdown，腾出空间后重试。导出的 Markdown 不含附件文件。若登出过程中其他窗口新增了草稿或待发内容，缓存会保留，请在原浏览器重新登录并处理。另一端删除标签后，Windows 会在收到该操作的明确拒绝、核对标签树后重新发送保存版，保留其余有效标签。必要时再点一次同步。

## 代码导航

| 位置 | 职责 |
| --- | --- |
| `src/app/cloud.rs`、`src/remote.rs` | 桌面登录、调度、WinHTTP、DPAPI |
| `src/store/cloud*`、`src/online*` | 本地版本队列、收件箱、冲突保留和文件落地 |
| `cloud/worker` | 认证、设备、DO 事务、不可变版本、历史与对象校验 |
| `cloud/web/src` | 编辑器、IndexedDB、发送和拉取、历史界面 |
| `cloud/build-pwa.mjs`、`cloud/shell-worker.js` | 构建资源版本和离线缓存 |
| `cloud/test`、`cloud/web/browser.mjs`、`cloud/worker/library.test.mjs` | 跨客户端联测和模拟服务 |
