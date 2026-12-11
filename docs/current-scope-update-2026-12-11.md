# 当前范围分析、阅读交互与 API 授权修复

日期：2026-12-11（Asia/Shanghai）

Atlas 版本：0.1.3。为避开本地链接已可能加载的中间页面，最终交付再次递增资源版本。

## 主要问题与处理

### 1. Rust 文件右键分析后仍是全图，或完全没有连线

在 Runlume 的已有图缓存中，`crypto.rs` 有 18 个源码节点和 17 项父归属，但没有任何触及这些节点的边；`autonomy_admission.rs` 在磁盘存在，却没有进入图节点。这不是单纯的 SVG 颜色或显示开关问题。

原分析流程让全项目节点及依赖关系先占用有限预算，导致当前文件的符号和调用关系缺失。当前实现引入明确的文件/目录调度范围，保留真实 Cargo 包、构建目标和模块来源身份，优先为所选源码及关系保留预算，再补其它源码和依赖信息。文件范围不能完整容纳时明确报错；目录或包允许部分覆盖，但必须保留真实文件及其父链，并报告不完整范围。

所有可见右键入口统一为 **Atlas：分析当前**：Rust 源码正文使用本次编辑器，项目树支持 Rust 文件、目录和 Cargo 包，标签页支持 Rust 文件和 Cargo.toml。失败信息保留到首次页面 ready，避免错误后把全图展示成成功结果。所选范围只沿真实关系展开一跳上下游，不沿项目包含关系扩散到整个项目。

保存视图后重新加载插件，会恢复该文件、目录或包的分析优先级。普通选中节点不自动改变后台分析范围。

另修正聚焦模式末尾的排序：原有加权轮转不能被重新排成所有调用在前，否则密集调用会再次挤掉实现、类型使用和普通引用。

### 2. 阅读交互

- 源码行号使用不透明底色和固定层级，横向滚动时不会透出代码；短行、空行和长行的选中底色覆盖同一完整内容宽度，折行模式仍限制在面板内。
- 文件、模块、函数/方法、类型、trait、impl 等采用克制的类型颜色，地图标记、类型文字与导航保持一致；选中底色沿用宿主主题。
- 画布可在 Atlas 可用区域内最大化，提供退出按钮和 Escape；保留视角与侧栏宽度。这不是 macOS 原生全屏，也不冒充旧宿主不具备的独立工具窗口。
- 阅读栏标题按钮改为固定状态。未固定时点节点打开、点画布空白收起；固定后保持展开。平移、拖节点及点边不会误收起，选择、笔记草稿和宽度保留。
- Runlume 的 backend 是 IDE 项目内部独立 crate，不能仅因 Cargo 的 workspace membership 为 false 就禁止源码定位。现在根据真实项目内源码节点判断可定位性，后端继续验证路径、版本与来源。

### 3. DeepSeek 基础地址及网络权限

填写 `https://api.deepseek.com` 会规范化为 `https://api.deepseek.com/chat/completions`。其它基础地址保留已有路径前缀；完整 Chat Completions、Responses 端点保留各自协议。不会通过额外 HTTP 请求试探协议或自动切换模型。

OpenIDEA 0.1.59 的网页消息不是允许弹出首次域名授权的原生用户动作。因此即使插件声明 `net:ask`，直接在网页点击 AI 请求仍可能收到 `net:api.deepseek.com` 拒绝。

修复使用公开宿主能力：在首跳网络权限拒绝时保存 pending 请求及公开配置指纹，明确显示“等待网络授权／尚未发送”，由项目通知提供“授权并继续”。用户点击原生通知后，经宿主逐域名确认再发送同一请求。网页只可重新显示通知或打开插件权限，不可替用户授权。

续发前核对项目、请求状态、源码锚点、图快照和配置；先持久化消费续发记录，再开启网络。取消、重复点击或旧配置不会重发。只有初始域名在发送前被拒才进入等待授权；其它域名的重定向拒绝属于已发送后可能发生的失败，不会错误提示尚未发送或重放请求。

参考：

- [DeepSeek 官方调用说明](https://api-docs.deepseek.com/)
- [DeepSeek 协议端点说明](https://api-docs.deepseek.com/guides/build_a_chatbot/)
- 已安装宿主对应源码：`crates/ide-plugin/src/wit_host.rs` 的 `net_request` / `ask_net`，以及 `runtime.rs` 的调用身份处理。

## 实际验证记录

### Runlume 只读入口验证

通过真实 `Main::run_command("analyze-current")` 和 SDK MockHost 消息链读取实际项目源码；所有 Atlas 写入只发生在 MockHost 内存，没有修改 Runlume 的业务文件或真实 .atlas。

| 右键范围 | 范围源码节点 | 调用边观测 |
| --- | ---: | ---: |
| backend/src/modules/agent/autonomy_admission.rs | 2 | 2 |
| backend/src/modules/agent/approval/crypto.rs | 18 | 7 |
| backend/src/foundation/context.rs | 17 | 11 |
| backend/src/modules/agent/approval | 244 | 90 |

这些是有界语法分析结果，仍有覆盖截断；调用候选不等于编译器确认的动态执行关系。真实 crypto 图加载浏览器后，默认折叠视图有 16 个节点、32 条可见边，其中 4 条调用投影；展开继续使用原始来源证据。点击边突出两端，定位请求绑定正确项目、快照与节点。

### 定向回归

- 分析核心的目标身份、文件/节点/边/JSON 预算：14 项及后续 5 项边界验证通过。
- 文件命令 7 项，目录/包命令 2 项通过。
- 范围图、目录布局和独立 crate 源码导航纯函数：16 项通过。
- 浏览器源码背景、行号、颜色和错误回放：22 项通过。
- 画布最大化与侧栏固定：28 项通过。
- 文件/目录/包范围 UI：21 项通过。
- 实际 crypto 图浏览器链路：9 项通过。
- 等待网络授权 UI：14 项通过，没有实际模型调用。
- AI 协议：22 项通过；API 授权与既有流式桥接：11 项通过。
- 保存范围恢复：1 项集成回归覆盖文件、目录、包重载与刷新，另有路径编码边界单测通过。
- 密集 1,800 次调用公平性：同一个文件/目录用例先红后绿，四类关系、父边与 4 MiB JSON 边界验证通过。

浏览器检查为隔离页面和可验证消息桥，不冒充已经在运行中 IDE 完成原生权限对话框、系统独立窗口或真实模型网络验收。

## Markdown 导出与宿主补丁

Markdown Exporter 0.2.1 已修正项目树和标签页的目标条件，明确指定无效文件时不再回退到另一个活动 Markdown。源码编辑区已有菜单继续保留。

预览区缺少菜单必须由宿主补充。补丁使用内部 `editorPreview` 位置映射既有插件 `editor.context`，捕获实际被右键点击的 Markdown 源码槽，让过滤、参数和执行使用同一个来源。缺失或销毁的来源只保留复制菜单，不能借用其它编辑器。

宿主新增 4 项预览/分栏集成回归、9 项原菜单回归及类型检查、定向 lint 均通过；已安装 0.1.59 对应源码副本也通过同 4 项回归。宿主补丁独立提交在 `fix/markdown-preview-plugin-menu`，原 openidea/main 保持干净。

Markdown 插件未重新建立本地链接。运行中的旧宿主尚未替换；只有包含预览补丁的宿主构建才能显示预览导出菜单。

## 最终构建记录

- `cargo fmt --all -- --check` 和 `cargo clippy --locked --all-targets -- -D warnings` 通过。Clippy 告警按建议修正，没有关闭规则。
- Atlas 0.1.3 release WASM 构建通过，`openidea-plugin check` 及独立包校验通过，插件 API 1.22。
- 包路径：`dist/treedeep.atlas-0.1.3.oiplugin`，812,940 字节（793.9 KiB），本地未签名包。
- Atlas 包 SHA256：`3a1882e194f347682f021499b70d9fc1b5a242c701268748165ad5fe5eff698f`。
- WASM 2,294,324 字节，SHA256：`7dcf6e9d869b664c9de3e8762b3971102fdd45ba99f75a2a8fb368f9b0af14b8`。
- 包内 17 个文件均逐字节匹配当前项目；不包含 tests、fixtures、examples、target、node_modules、.atlas 或 Git 数据。核验清单在本地 `dist/package-audit.json`。
- 既有本地链接仍是 `treedeep.atlas → /Volumes/T-DATA/RustProjects/openide_plugins/treedeep-atlas`；CLI 确认已链接。旧页面需在 IDE 中重载后使用最终版本，未宣称读取到运行窗口的当前版本。
- Markdown Exporter 0.2.1 本地提交 `84cd6a7ab5a46408a3c84b70baa82b3309322690`；未签名包 12,307,925 字节，SHA256：`83e5cdfd3dfe89dd7b3ea2d30106f5392e2106a02511b1a793658a12b1b5a686`。仅 10 个必要文件，未重新链接或安装。
- 宿主补丁本地提交 `9cbbd337d76ac1ecd80bde6f44b7ae8092150e68`，正常通过 pre-commit 的 lint/format。独立工作区为 `../openidea-worktrees/markdown-preview-menu-20261211`。

宿主灰标 App 正按 `dogfood:local --build-only` 构建：固定 Node/pnpm 已就绪，frozen-lockfile 安装、普通 TypeScript 检查、Vite 和 WebKit 检查均已通过，原生 release 编译尚在进行。该构建共享正式版应用数据与单实例，只准备制品，不安装或启动；完成结果单独记录。
