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

兼容后端要求显式 compatible-api、完整 /chat/completions 端点和模型名。仅支持 HTTPS 或明确的本机 HTTP，拒绝带用户信息、查询参数或片段的端点。宿主秘密使用已声明 atlas-model-key，通过 Bearer {{secret:atlas-model-key}} 注入；它是插件的宿主秘密，项目配置只保存引用，不保存密钥。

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

实际执行 cargo check --locked 与 cargo clippy --locked --lib --test bridge_integration -- -D warnings，均通过。最终 cargo test --locked --lib --test bridge_integration 通过 25 项库测试和 21 项桥接集成测试，零失败；其中库测试包含 notes/store 及五项桥边界测试。测试通过公开 Views 管道和 SDK MockHost，而不是仅验证序列化辅助函数。关键覆盖：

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
