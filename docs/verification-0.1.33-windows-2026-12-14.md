# Atlas 0.1.33 Windows 窗口一致性验证

日期：2026-12-14（Asia/Shanghai）

## 结论与交付范围

Atlas 0.1.33 与配套 OpenIDEA 宿主补丁已通过 Windows 原生独立窗口、浮动窗口、返回停靠、浅色／深色主题，以及原生关闭后重新打开的验证。切换后项目 ID、项目根目录、源码快照、节点／关系集合、已保存视图与 revision 均一致；当前阅读标签页、选中源码、缩放和平移得到恢复。

完整修复需要两部分同时部署。Atlas 自包含发布页面解决资源加载，宿主补丁负责跨窗口消息路由与迁移前的状态交接。**原版 OpenIDEA 0.1.60 仅升级 Atlas 仍不足以修复全部问题。**

本次使用独立 dev 应用身份验证，没有替换、重启或改写用户正在使用的正式版 IDE，也没有发布市场版本、推送仓库或合并 main。

## 最终安装包

| 项目 | 结果 |
|---|---|
| 文件 | `dist/treedeep.atlas-0.1.33.oiplugin` |
| 插件版本 | 0.1.33 |
| 签名发布者 | treedeep |
| SDK / CLI | OpenIDEA 0.1.60 |
| API 要求 | `^1.23` |
| 页面入口 | `web/atlas.html` |
| 包大小 | 1,789,773 bytes |
| CLI 包检查 | ok |
| 包内文件一致性 | 34 个非签名文件逐字节匹配工作区 |
| CSS / JS 子资源请求 | 均为 0 |

安装包 SHA-256：

```text
971b3b5d76d80bdb1cabccd05fcfa387a8c047c0529599060cab3289552db778
```

Wasm：4,819,503 bytes，SHA-256 `2b1bff874850c196fac8cccb92c6fdd68fc9185fadda537b198058803d2a9076`。

生成页面：458,206 bytes，SHA-256 `05ca2013b28ec0be1e5d5a4b357c9f796260e51b21982f799f144ea4c3d130a4`。

最终签名包已通过正式安装预览与安装 IPC 装入隔离 dev 环境；预览返回 `unsigned: false`、`signerChanged: false`。证据见 `dist/ui-window-0133/package-integrity.json`、`package-check.log`、`build.log` 与 `pack.log`。

## 原因与修复

### 1. 页面进入新窗口后丢失样式与脚本

旧版页面依赖多个 CSS 与 JavaScript 子资源。Windows WebView2 中将自定义协议 iframe 移到新窗口时，可以出现主文档可见而子资源失败，表现为巨大的黑色 SVG 标志。

在真实 Windows IDE 中安装旧 Atlas 0.1.31 后，独立窗口重现了该现象，见 `native/01-before-0131-window.png`。该对照已经使用修复后的宿主，因此将页面资源问题与消息桥问题分开验证。

Atlas 现在通过 `tools/build-web.mjs` 生成自包含发布页，内联四份样式表并打包模块脚本；可编辑源码保持分文件。构建提供过期检查，生成页采用固定 LF 行尾。

### 2. 消息桥未跟随 iframe 所在窗口

原有宿主监听和回包固定在主窗口，迁移后的页面无法完成同一套宿主握手，导致“等待宿主／等待项目上下文”、默认主题、空地图或禁用按钮。

宿主现在根据 iframe 当前 owner document 注册、解除消息监听，并在正确窗口上下文中回包；迁移前先注册弹窗 document，避免丢失首次 ready。保留 iframe 来源检查、沙箱及原有能力授权。

### 3. 重载恢复了旧的手动保存视图

页面重载时只有手动保存的视图可以恢复，用户当前选中项、筛选与画布位置会回到旧值。

Atlas 增加会话内临时视图 checkpoint，并校验项目、根目录、源码快照、页面实例及递增序号。宿主迁移前等待成功 ACK，超时或拒绝时保留当前窗口。临时视图上限为 512 KiB，正常交互采用 250 ms 合并、去重与单个在途请求；插件 checkpoint 超时 2500 ms，宿主迁移超时 3 秒。

临时状态不会改写手动保存视图、增加 revision、重新分析源码或自动保存配置。未保存的设置、笔记、阅读记录及待接收解读结果会阻止迁移，保留输入；正文和密钥不进入该缓存。原生关闭会先交接当前视图，再保持原有隐藏和模式偏好语义。

## Windows 原生验证

### 环境与方法

- 宿主基线：OpenIDEA v0.1.60，`f18c9e997`。
- 宿主补丁分支：`fix/plugin-detached-window-bridge-20261214`。
- 宿主补丁提交：`0d19af60e5968485b5bb7664786098f8604f4fd7`。
- 独立应用身份：`ai.l0ng.openidea.dev.w51fc851e3206b9d4`。
- 原生进程 PID：36232；MCP 端口：9223；Vite 端口：16588。
- 安装最终签名 Atlas 0.1.33；使用无外部依赖的合成 Rust fixture。
- fixture 的分析和初始视图通过正式 `plugin_view_event` IPC 准备；窗口切换调用宿主正式 action。没有把这些操作描述为 iframe 内鼠标点击。
- 使用实际 iframe 与后端消息核对数据，Windows UI Automation 只读核对可见内容；截图来自对应原生窗口的 PrintWindow 或原生 MCP 截图。
- 原生关闭测试调用实际 Tauri `NativeWindow.close()`，产生真实 close-request 事件。
- 为避免 Vite HMR 产生独立调试模块，正式 action、store 与观测器均采用正在运行页面实际引用的模块 URL。

### 结果

| 场景 | 主题 | 数据和视图结果 |
|---|---|---|
| 独立窗口 | 浅色 | 项目／快照／图集合相同，地图与源码阅读正常 |
| 切换浮动窗口 | 深色 | 主题正确，项目／图／选中源码保持 |
| 浮动窗口原生关闭并重新打开 | 深色 | 关闭前 checkpoint，隐藏后仍保留 float 模式；重开恢复相同状态 |
| 返回停靠窗口 | 浅色 | 项目／图与视图保持；停靠面板最大化后正常显示 |

每次比较均检查同一个项目、根目录与快照，完整工作图的 **10 个节点、14 条关系** ID 集合一致。已保存视图和 revision 保持不变，revision 为 1。当前标签页为 map，缩放为 0.7，平移为 (24, 20)。

不同计数的含义如下，不能互相替换：

| 统计口径 | 实际结果 |
|---|---|
| 源码分析目标 | 1 / 1 完成 |
| 归档累计 | 2 个文件（含清单）、9 个节点、12 条关系 |
| 当前工作图 | 10 个节点、14 条关系 |
| 折叠后的可见画布 | 4 个节点、3 条连接 |

UIA 检出了 fixture 项目、`NativeWindowMarker` 与 `ATLAS_NATIVE_WINDOW_VERIFIED`，并核对工具栏按钮可见和启用。该 fixture 界面仍明确显示“部分覆盖／源码分析已截断”；本次不将窗口连续性验证冒充语言分析的完整语义覆盖。

保留证据位于 `dist/ui-window-0133/native/`：

- `report.json`：项目、快照、图 ID 集合、逐场景比较、原生关闭证据与验证方法。
- `01-before-0131-window.png`：旧页真实黑色巨大图标。
- `02-after-0133-window-light.png`：修复后原生独立窗口。
- `03-after-0133-float-dark.png`：修复后深色浮动窗口。
- `04-after-0133-dock-light.png`：返回浅色停靠窗口。
- 对应 capture／UIA JSON，以及 fixture 的 `Cargo.toml` 和 `src/lib.rs`。

前三张对照图的客户区均为 1280 × 900 logical，DPI 120；原生 PNG 为 1618 × 1172。停靠截图来自真实主窗口，其尺寸不用于外观像素级比较。

## 浏览器交互验证

浏览器实验运行真实生产 iframe 桥和弹窗 helper，另行注入子资源失败，覆盖三组对照：原页与旧宿主、自包含页与旧宿主、自包含页与修复宿主。前两组分别重现资源或握手问题，第三组恢复。

测试先通过真实页面操作保存视图 A，再生成不同的未保存视图 B，改变选中节点、关系、节点和关系筛选、节点位置、缩放、平移及图例高亮。连续两轮“浮动 → 独立 → 停靠”，每次 iframe 重新加载后直接比较状态，未先重选节点或重新打开地图。

对原生菜单迁移协议的浏览器模拟扣留 checkpoint ACK 时，旧模式和 DOM 保持；释放 ACK 后恢复最后一次修改 C。未保存设置和笔记分别验证了拒绝迁移、保留输入和缓存中不含正文。

正向场景记录 7 次 iframe 加载、32 次 Atlas 请求、8 次 checkpoint ACK，仅 1 次明确保存；已保存 A 与 revision 始终不变，revision 为 4。修复场景页面错误、console 错误和失败资源请求均为 0。坐标比较容差为 `1e-6`。

证据：`detached-view-report.json`、`runtime-view-evidence.json` 及 cycle 截图。浏览器报告保留 `nativeWebView2Verified: false`，原生 Windows 验证单独记录，二者不混淆。原生测试使用已保存初始视图；更丰富的未保存选择／拖拽／筛选交互在上述浏览器实验及真实 Rust 消息桥测试中验证。

## 自动化结果

| 验证 | 结果 | 证据 |
|---|---|---|
| Atlas 前端测试 | 260 通过，0 失败，20 文件，18,689 断言 | `unit-atlas.log` |
| Rust library 测试 | 122 通过，0 失败 | `rust-lib.log` |
| 新增真实消息桥定向测试 | 4 通过，0 失败 | `runtime-view-targeted-tests.log` |
| runtime view 前端定向测试 | 12 通过，已包含于上述 260 项 | 同上 |
| 自包含页过期检查 | 通过，458,206 bytes | `web-build-check.log` |
| 宿主窗口与消息桥回归 | 135 通过，0 失败，10 个文件 | 宿主 `vitest.json` |
| 宿主文本目录与国际化 | 83 通过，9 项既有跳过，0 失败，2 个文件 | `i18n-vitest.json` |
| 宿主 TypeScript 类型检查 | 通过，退出码 0 | `sources.json` 的 `typecheckExit` |
| 宿主 6 份生产文件定向 lint | 0 警告／错误 | `lint.txt` |
| Wasm release 构建、签名打包和包检查 | 通过 | `build.log`、`pack.log`、`package-check.log` |

Rust 定向测试还验证：取消 `project.write` 权限后，六次模式请求及临时恢复仍成功，磁盘 manifest、手动保存视图字节和 revision 不变；插件重启后只恢复手动保存的 A。

宿主 9 个 skip 为已有的部分语言完整文本覆盖检查，本次没有添加 skip；中文完整覆盖检查通过。此前重复运行的 78／123／135 项结果不累计到上述数量。

## 补丁与后续部署

宿主补丁仅含 19 个文件（13 修改、6 新增），包括消息路由、迁移等待、原生关闭、测试、文档与中英文提示。排除构建生成的 `src/bindings.ts` 及 vendor MCP permissions 文件；不修改 WIT、能力授权或 iframe 沙箱。

部署顺序是先使用合入该补丁的 IDE 构建，再安装本报告的签名 Atlas 0.1.33。更新 SDK／CLI 负责插件编译和打包，不会自动替换已安装 IDE 的宿主前端代码。

强制结束进程或宿主退出不能保证最后一次尚未确认的编辑得到交接。普通插件重启仍以用户手动保存的视图为准，这与会话内临时迁移状态的生命周期一致。

本版本同时包含已完成的实际用量、动态批次和单文件关系分页修复。此前性能验证的完整计数、Wasm 哈希与耗时见 [0.1.30 专项验证](verification-0.1.30-2026-12-14.md)，本次不把旧性能结果重新计为 0.1.33 的性能测量。
