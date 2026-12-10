# Atlas V1 宿主桥与 AI 实现记录

日期：2026-12-11（用户项目时区）。

## 已实现范围

本次修改包括：

- src/lib.rs：真实 Plugin、Views、McpProvider trait 和 register_plugin!(Main, views, mcp) 导出。
- src/bridge.rs：项目作用域、消息路由、分析输入采集、源码预览/跳转、语义补边、外部库展开、成果持久化、事件失效和双向大消息分片。
- src/ai.rs：明确选择的宿主 Agent/兼容 API 后端、源码上下文预算、请求校验、SSE 生命周期和结果校验。
- src/ai/*.schema.json：正式 MCP 工具输入 schema。
- plugin.toml：命令、网页、MCP、权限、秘密声明、TreeDeep 作者/官网与 Overview/What's New/图标。
- tests/bridge_integration.rs，以及桥模块内的 SDK 边界测试。

未加入收费、激活、许可或加密实现；未修改宿主。最终 Wasm 构建、插件 check、用户追加授权的本机链接由主控统一完成。

## SDK 证据与权限

Cargo.lock 固定 openidea v0.1.59，提交 d63a0b9f5c0ceb86777fb662656c304871606fb2；该 SDK 的 API_VERSION 为 1.22，manifest 使用 ^1.22。能力来自该版本公开源码：

- Views::handle 接收 ViewEvent::Message；网页使用正式 openidea.postMessage/onMessage。
- 包内网页由 contributes.views.web 指向 web/index.html；无需把静态 HTML 塞进 Rust 字符串。
- 宿主 Agent 的 start_agent_task 只创建未发送任务，不能据此声称模型已执行。
- fetch_stream 返回响应头后可用 ResponseStream::read(max, 0) 非阻塞读取；secrets 通过请求头模板由宿主替换，没有读取秘密明文的插件 API。
- schedule 最短间隔 250ms；post_view_message 单条上限 8 MiB。MockHost 未执行该消息大小限制，因此桥自身控制分片大小。

| 权限 | 用途 |
| --- | --- |
| project.read / project.write | 当前项目源码读取，成果仅写 .atlas/ |
| editor.read / events | 未保存内容、当前选择、源码事件失效与定时推进 |
| ide.commands（可选） | 仅以固定动作与固定目标请求 Atlas 独立/停靠窗口；未注册动作明确报错 |
| code.semantics（可选） | 宿主现有 definitions/references/implementations |
| process:cargo（可选） | 用户明确启用后的 offline、locked metadata |
| agents（可选） | 用户选择 provider ID 后预填未发送任务 |
| net:ask / secrets（可选） | 明确配置的兼容 API 及宿主秘密注入 |
| vcs.read（可选） | 可用时保留当前 commit |
| fs.read:~/.cargo/registry/src / fs.read:~/.cargo/git/checkouts（可选） | 已解析且已授权的 Cargo 源码缓存；不覆盖 credentials.toml |

## 项目与源码边界

每次调用都从 Invocation::project() 取得项目，外部依赖的目录绝不替换成果数据根。HostFiles 仅接受项目相对 .atlas/... 路径，由 SDK 执行最终 canonical path 和权限检查。加载损坏清单不重置，保存使用候选 WorkspaceData 克隆；只有存储提交成功后才替换内存状态。用户刷新会重新读取最新修订，从其它窗口造成的保存冲突中恢复。

输入只包含已授权的 Cargo 清单/锁文件与 Rust 文件，排除 .atlas、.git、target、node_modules。默认设置由公共模型控制；桥另外限制文件数最多 4000、单文件最多 2 MiB、节点最多 20000、源码总量 32 MiB；与成果配置的验证上限保持一致。发现或读取触及上限时保留 partial/truncated 信息。

除初次 ready 外，所有 UI 消息必须携带当前 projectId；选源、跳转、语义、外库展开、笔记保存/迁移、阅读或视图保存和 AI 请求还必须携带用户所见的 expectedSnapshotId。消息排队期间发生刷新，即使 nodeId 与成果 revision 没变，也不会自动绑定到新源码。只有保留原锚点的既有历史阅读正文编辑可以脱离当前图快照。

源码预览会重新读取文本并比较整个文件的内容 hash；未保存编辑参与分析并保留 unsaved 标记。失效图仍可显示历史摘录，但不能跳转、改绑新笔记或接受旧 AI 写回。open-source 对项目内当前源码使用 host::open_location；外部缓存只在 Atlas 自有预览中阅读。

宿主语义补边保留实际位置、UTF-16 坐标、证据和 200 条上限。无法映射到当前有界图的语义位置计为 unresolved，不制造目标节点。来自已运行语言服务器的 references/implements 与语法调用候选分开呈现。

外部库展开仅使用已解析 Cargo package identity 的 manifest 路径，限定 registry/src 或 git/checkouts 源码缓存，跳过符号链接并限制目录深度和文件数量。SDK 拒绝权限后不尝试其它文件系统接口。项目外 path dependency 与自定义缓存根若不在本版本声明权限范围内，会明确返回不支持/未授权。

## 解析生命周期

proc-macro2 1.0.107 的公开 extra::invalidate_current_thread_spans() 用于释放当前线程保留的源码映射。桥在 analyze/analyze_external 返回纯字符串和数值组成的 Graph 后，成功或失败均清理；语义查询的 AST/visitor 则先离开内部作用域，再清理。插件 actor 为串行调用，不能在仍持有 AST/Span 的分析函数中提前清理，也不改变纯分析 API 对其它调用方的语义。

源码事件采用失效标记与 500ms 合并后有界重建。AI 流与源码刷新定时器名称分别由 projectId 派生，长度不超过 SDK 的 128 字节限制；事件只处理对应项目，后续调度仅查看该项目的活动流，项目关闭只取消自己的定时器。自己的 .atlas 写入不会触发源码分析循环。当前实现没有宣称完整增量编译器或运行轨迹采集。

## AI 生命周期

默认模式为 host-agent，但没有默认 provider；用户必须提供宿主已有的 provider ID。请求先保存，再调用公开 API 预填任务，返回 handed-off/host-prefill，等待用户在宿主审核发送。MCP 工具为：

- treedeep_atlas__atlas_query：当前调用项目的有界结构查询。
- treedeep_atlas__atlas_context：请求指定的源码上下文。
- treedeep_atlas__atlas_submit：追加结构化分析结果。

结果必须匹配 projectId、requestId、graphSnapshotId，且引用请求的已知 citation key；保存前再次核对源码 hash。完成请求的同内容重复提交返回既有记录，不增加修订；不同内容、取消、失败、错误后端或过期快照不会覆写当前成果。来源不同的同名包不会混入选择节点的分析列表，旧结果标为 historical。

兼容后端要求显式 compatible-api、完整 /chat/completions 或 /responses 端点和模型名，按地址选择实际协议。仅支持 HTTPS 或明确的本机 HTTP，拒绝带用户信息、查询参数或片段的端点。宿主秘密使用已声明 atlas-model-key，通过 Bearer {{secret:atlas-model-key}} 注入；它是插件的宿主秘密，项目配置只保存引用，不保存密钥。

等待响应头最多 8 秒；随后每 250ms 非阻塞读取最多 64 KiB。SSE 总量上限 2 MiB，结果文本上限 512 KiB；遇到错误事件、无效 JSON、token 截断或无效引用不保存为完整分析。取消立即关闭本地流并保存拒收状态；宿主 Agent 任务仍需用户在宿主中停止。秘密、网络和模型执行验收全部使用 MockHost 合成数据，开发中没有调用真实模型或读取真实凭据。

启动或流读取失败时，failed 状态成功提交后会立即广播完整 state 和新 revision，避免 UI 继续使用旧修订导致下一次保存必然冲突。如果失败状态本身未能保存，progress 明确标记 saved:false 并说明未保存。

上下文只选定节点及其有限邻接证据。源码摘录唯一出现、按 UTF-8 字节计量：总量最多 32 KiB、每个最多 8 KiB；引用元数据不重复携带 excerpt，完整上下文 JSON 最多 96 KiB。事实、语法候选、AI 推断与未知分别约束。历史阅读记录允许继续编辑摘要，原有锚点保留；新增锚点才要求当前源码验证。

## 双向消息传输

业务消息仍为 {requestId,type,payload} 和 {requestId,type,ok,data,error}。超过 1 MiB 的完整 envelope 透明分成 transport-chunk：

- 出站分片字段位于 data，入站位于 payload。
- 每片原始 UTF-8 文本最多 256 KiB，最多 80 片，完整/累计预算 20 MiB。
- 入站最多四条并发传输，30 秒到期；允许乱序和完全相同的重复片。
- 冲突片、跨项目片、更换 requestId、嵌套分片和越界输入被拒绝。
- 重组并核对项目归属前不执行导入或其它写操作。
- 前端重组后进入原有项目/请求/快照校验逻辑，不更改业务状态模型。

该层让合法的大导出副本可以原样导入，也避免 graph 与 workspace 合并时超过宿主 8 MiB 单条限制。

## 验证与已知限制

实际执行 cargo check --locked 与 cargo clippy --locked --lib --test bridge_integration -- -D warnings，均通过。最终 cargo test --locked --lib --test bridge_integration 通过 28 项库测试和 24 项桥接集成测试，零失败；其中库测试包含 notes/store 及五项桥边界测试。测试通过公开 Views 管道和 SDK MockHost，而不是仅验证序列化辅助函数。关键覆盖：

- 项目绑定、无项目错误、真实源码/未保存内容、当前编辑器定位；
- 追加笔记、重载恢复、保存拒绝不修改内存、修订冲突与刷新恢复；
- 缺项目/快照字段、旧快照排队写入、等长源码改动保持稳定 nodeId、跨项目碰巧同 revision 时的拒收；
- 历史阅读正文编辑保留原锚点；
- 文件事件失效、自有数据排除、语义坐标与 confirmed 证据；
- 宿主预填、MCP 幂等/跨项目/取消/源码过期；
- SSE 完成、取消、协议错误、未收到文件事件时仍检查实时源码 hash；
- 两个项目的流和刷新并发推进、关闭单项目时互不干扰；
- 失败请求提交后 UI 取得新 revision 并可直接保存笔记；
- Unicode 位置、上下文预算、双向分片乱序/重复/冲突/过期/超限，以及大成果导出导入；
- 外部库授权拒绝、真实 mock fs 读取、解析、预览和项目内成果保存。

MockHost 的 start_stream 只模拟进程句柄，不执行 on_process 注册的 Cargo 输出。因此 metadata 成功输出没有被伪报成 MockHost 验收：命令参数有独立测试，拒绝/降级走真实桥；外部库测试使用已解析图作为前置证据，再完整执行权限、文件读取、分析和消息路径。真实宿主 UI、真实语言服务器、真实模型端点的可用性仍需在用户相应环境与授权下确认；本报告不将 Mock 结果等同于这些集成已经运行。

## 后续实现：独立窗口请求与单击源码定位

本次跟进在 Atlas 的 `feat/atlas-v1` 既有提交 `bbc663c` 上实现；没有修改、安装或重启宿主，没有调用真实模型。

### 独立窗口公开接口

网页发送 `{requestId,type:"set-window-mode",payload:{projectId,mode}}`，mode 只允许 `window` 或 `dockPinned`。桥通过锁定 SDK 的 `host::execute_command` 调用以下固定动作：

| 模式 | 固定宿主动作 | 固定原始字符串参数 |
| --- | --- | --- |
| window | toolwindow.viewMode.window | plugin.treedeep.atlas.atlas |
| dockPinned | toolwindow.viewMode.dockPinned | plugin.treedeep.atlas.atlas |

`command`、`commandId`、`windowId`、`viewId`、`target` 等覆盖字段被拒绝。入口沿用项目绑定；无项目、跨项目、不支持的模式均不得触发宿主动作。命令面板同时提供 `open-window` 和 `dock-window` 两条 Atlas 命令。新增权限 `ide.commands` 为可选，拒绝时说明如何在宿主插件权限中授权，不绕过宿主授权流程。

成功响应是 `{projectId,mode,status:"requested",message}`，只表示宿主命令请求返回。它不包含 `opened:true`，也不把模式写成已经生效的工作区状态。公开 API 没有工具窗口创建成功事件、当前模式查询或动作列表接口；`capabilities.windowModeRequests` 仅表示 Atlas 已接通这一请求协议，`windowModeStatus:"host-command-required"` 明确实际宿主能力须以命令结果为准；不提供已确认宿主支持独立窗口的布尔字段。窗口创建由宿主完成，宿主还可能因系统窗口创建失败而恢复停靠。

### 源码证据与当前安装包限制

本机宿主源码根为 `/Volumes/T-DATA/RustProjects/openide_plugins/openidea`。只读检查时工作树干净，HEAD 为 `8d41da84d`。真正独立工具窗口来自 `8899d27d4`（#9165），缩放修复为 `4e48f9038`（#9305）；Cargo、package.json 和 Tauri 配置仍标作 0.1.59，因此应用版本字符串本身不能证明该功能已包含。

证据链如下：

- `src/features/plugins/views/viewStore.ts` 的 `pluginToolWindowId` 与 `viewWindows.tsx` 的未分组视图注册确定了 Atlas 的固定目标。
- `src/workbench/toolwindows/actions.ts` 注册 `toolwindow.viewMode.window` 和 `dockPinned`，以字符串参数选择工具窗口。
- `src/features/plugins/runtimeUi.tsx` 的 `answerCommand` 原样传递参数；未知动作返回 `notFound`。
- `src/workbench/toolwindows/DetachedToolWindow.tsx` 将现有面板移入宿主创建的 `tool-window.html`。
- `src-tauri/src/windows.rs` 的 `project_popup` 限定同源演示页面并创建原生 `WebviewWindow`；`window` 模式不是内部 tab、放大或编辑区浮层。

锁定 SDK 对应的发布提交 `d63a0b9` 已有公开 `execute_command`，不需要升级 SDK。但该提交的工具窗口动作只有 dockPinned、dockUnpinned、undock，没有 window。旧版 `runtimeUi.tsx:answerCommand` 确实检查 `getAction` 并返回 `notFound`；旧版 `crates/ide-host/src/plugins/api.rs` 等待回执，将 `CommandAnswer::NotFound` 转为 `HostError::NotFound`。因此桥可以准确映射为 `WINDOW_MODE_UNAVAILABLE`，不会把未知动作当成功，也不会自动替换成 undock 或 maximize。

实际运行进程来自 `/Applications/OpenIDEA.app/Contents/MacOS/openidea`，Info.plist 的版本与构建号均为 0.1.59。限定的二进制常量检查找到了旧的 `cannot create window`，没有新独立窗口路径的 `tool-window.html` 或 `cannot detach tool window`；包内也没有散装前端 JS/HTML 可直接检查。结合发布提交行为，当前安装包不能被视为已经具备独立窗口。此次没有在原生宿主里实测创建窗口，MockHost 成功也不代表已安装包支持。

宿主已有的本机构建入口是 `pnpm tauri build --bundles app`，经 `scripts/tauri.ts` 转官方 CLI；beforeBuildCommand 为 `pnpm build`。这只是核实后的候选构建方案，本次没有执行。仓库中未发现 target/dist，环境 CARGO_TARGET_DIR 指向 `/Volumes/T-DATA/RustProjects/Leeway-build/cargo-target`，检查其 release/debug 与 aarch64-apple-darwin 对应标准路径也未发现可直接使用的 openidea 或 OpenIDEA.app。未来构建或安装由主控按用户授权另行决定。

### 精确源码定位

`open-source` 继续要求当前 projectId 和 expectedSnapshotId，并重新读取文本校验整个文件内容 hash。项目外或标记为 external 的节点在任何原生跳转前返回 PREVIEW_ONLY；即使 external 标记损坏，路径边界也独立生效。

函数、方法、模块、结构体、枚举、trait、union、类型、常量和命名宏使用对应 AST 声明的标识符位置，跳过文档/属性/可见性路径中的同名词。位置按 0-based、UTF-16 坐标交给正式 `host::open_location`，与宿主 `openLocation` 对接编辑器的方式一致。没有命名声明的文件、目标或控制流节点保留已校验源码范围起点。未保存内容优先参与定位，语法 AST 释放后仍清理 Span 映射。

新增三项桥接回归覆盖权限拒绝、固定命令/目标、不支持模式、跨项目、无项目、未知宿主动作、无替代动作以及普通函数/方法/raw 标识符、中文与 emoji 的 UTF-16 坐标、同名属性、无事件时的实时 hash 拒收和未保存位置。外部库边界测试还增加了 external 标记损坏时的路径防线验证。本轮 `cargo test --locked --lib --test bridge_integration` 通过 28 项库测试和 24 项桥接集成测试。

## Agent 结果接收与 Responses 补充

新增 src/bridge/agent_results.rs 与 src/ai/responses.rs，三种接收路径共用来源校验；MCP 握手仅记录运行时状态。文件轮询按项目有界调度，支持空闲实例恢复，失败与暂停不代表 Agent 停止。完整契约、限制与最终验证见 [本轮记录](ai-roundtrip-responses-2026-12-11.md)。
