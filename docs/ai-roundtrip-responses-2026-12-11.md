# Atlas IDE Agent 回写与 Responses API 更新

- 日期：2026-12-11（Asia/Shanghai）
- 项目：/Volumes/T-DATA/RustProjects/openide_plugins/treedeep-atlas
- 分支：feat/atlas-v1
- 实施基线：d8b8325

## 问题与结论

用户截图中，IDE Agent 已将分析 JSON 输出在聊天正文中并结束，而 Atlas 仍提示等待回写。聊天正文不经过 Atlas 的结果提交接口。当前公开 SDK 的 start-task 只建立待发送任务，返回任务 ID；没有公开的任务结束事件、聊天正文读取或任务状态查询。因此不能把“已创建任务”当成执行，也不能根据等待时长认定 Agent 已停止。

当前提示已改为“已交给 IDE Agent”，卡片显示问题、时间和短请求 ID，并提供检查结果、接收结果和停止接收。模型输出只有通过请求与来源校验并落盘后才显示为完成。截图中的 skills 上下文预算提示不是已确认的 Atlas 回写失败原因。

## 三条结果接收路径

| 路径 | 行为 |
| --- | --- |
| MCP | 发起前通过公开 mcp_stdio_command 判断宿主是否提供内置桥；Agent 按实际工具后缀发现 atlas_context / atlas_submit，以 accepted:true 作为提交回执 |
| 项目结果文件 | 工具不可用时，只允许写该请求在当前项目 .atlas/local/agent-results/ 下的专用派生文件；Atlas 校验后自动接收 |
| 手动接收 | 用户在原请求卡片粘贴已经生成的 JSON；支持截图中的 title、markdown、citations 三字段旧回复，显式绑定所选请求 |

mcp_stdio_command 返回 Some 只表示内置桥存在，不保证会话启用了该工具。收到合法 atlas_context 后，Atlas 才在运行时标记 contextReceived；它不代表模型正在运行。查询工具继续只读，不修改成果修订。接收文件时不需要关闭宿主权限控制；Agent 没有文件写入权限时，可以返回 JSON 供用户主动接收。

### 文件边界和恢复

接收路径只由已知请求 ID 的稳定摘要派生，不读取 JSON 自行指定的路径，也不遍历寻找其它请求的文件。使用当前项目根的绝对路径，避免相对路径回退到其它工作区成员。

先 stat 检查普通文件与 1 MiB 上限，再使用 read_bytes 读取磁盘内容并再次检查长度、UTF-8 和前后元数据。后台需要连续两次相同内容摘要才解析；半写入和暂时无效 JSON 保留等待，相同坏内容不每轮重复解析。明确手动检查可立即解析完整文件。

每个项目共用一个计时器，每 2 秒最多检查四个文件，按上次检查时间轮转。自动接收窗口最多约 10 分钟或每请求 300 次检查；暂停不表示 IDE Agent 停止，用户仍可检查结果或粘贴接收。调度失败和源码刷新失败会暂停并给出操作提示，不显示实际不存在的轮询。

宿主回收空闲 Wasm 实例后，保留的计时器可重新绑定项目、恢复持久化的 handed-off 请求和只读源码图，不要求 UI 再次发送 ready。已确认的 MCP 握手在当前会话手动重试时保留；插件重新实例化后不会假称仍知道会话连接状态。

### 统一校验和持久化

MCP、文件和手动接收都复用 accept_result。校验 projectId、requestId、graphSnapshotId、已知 citation、源码全文 hash、请求状态和存储修订；不会把旧结果绑定到当前选择的新节点。

自动文件要求完整六字段信封：projectId、requestId、graphSnapshotId、title、markdown、citations。手动接收仅在全部身份字段缺失时补入原请求身份；部分身份、冲突身份、额外字段、前后解释文字或超限结果拒绝。结果正文最多 512 KiB。

取消后拒绝晚到结果；完成请求的相同结果幂等返回，内容不同不能覆盖。提交成功后停止扫描，原始派生文件保留；保存失败不会先删原文件。原源码版本已改变时，现有策略拒绝旧回复作为当前分析，需在新版本上重新发起。

AiRequest 增加兼容旧数据的可选 hostAgent 信息，用于记录公开任务 ID 和发起时的 MCP 可用性。旧请求仍可手动接收，无需迁移或清空 .atlas。

## Responses 与 Chat Completions

设置字段改为“模型 API 地址”。按完整地址的真实路径选择协议，不进行额外的网络探测或模型调用。

| 地址示例 | 请求与回复 |
| --- | --- |
| https://your-provider.example/v1/chat/completions | messages；支持 Chat SSE 与服务端一次性 JSON |
| https://your-provider.example/v1/responses | instructions + input/input_text，stream:true、store:false；支持 Responses SSE 与服务端一次性 JSON |

支持自定义基础路径，只要求完整端点以 /chat/completions 或 /responses 结尾；继续限制为 HTTPS 或明确的本机 HTTP，不接收 URL 中的凭据、查询参数和片段。模型和密钥仍由用户配置，密钥继续保存在宿主秘密服务。

Responses 接收 output_text 增量和 response.completed 的完整 output；完成正文不与增量重复拼接。Chat 保留 stop / [DONE] 完成规则。两种协议都检查错误、拒绝、空正文、未完成和 token 截断；普通网络 EOF 不视为成功。总响应继续限制为 2 MiB，正文 512 KiB，并保留超时、并发和取消限制。

官方协议依据：

- [Create a model response](https://developers.openai.com/api/reference/resources/responses/methods/create)
- [Responses streaming events](https://developers.openai.com/api/reference/resources/responses/streaming-events)

宿主能力依据：

- openidea/sdk/rust/openidea-plugin/wit/agents.wit
- openidea/sdk/rust/openidea-plugin/wit/events.wit
- openidea/sdk/rust/openidea-plugin/wit/mcp.wit
- openidea/sdk/rust/openidea-plugin/wit/workspace.wit
- openidea/crates/ide-host/src/plugins/mcp.rs

## 文案

- IDE Agent 模式：在 IDE Agent 中解读。
- 兼容 API 模式：AI 解读。
- 关闭状态：AI 已关闭。
- 交接卡片：已交给 IDE Agent；尚未收到结果时可检查结果或接收已有回复。

## 验证记录

| 验证项 | 结果 |
| --- | --- |
| Rust 各测试目标 | 累计 104 项通过：lib 32、AI 协议 18、分析引擎 22、桥接 31、存储 1 |
| 前端纯逻辑 | bun test tests/ui-core.test.js 全套退出码 0；本轮新增 2 项、15 条断言独立通过 |
| 浏览器交互 | 本轮定向回归 17 项通过；输入反馈修正后再验 3 项通过，均无 JavaScript 错误 |
| 严格静态检查 | cargo clippy --locked --all-targets -- -D warnings 通过 |
| 格式与差异 | cargo fmt --all -- --check、git diff --check 通过 |
| 发布构建 | openidea-plugin build 通过，Wasm release、插件 API 1.22 |
| 安装包检查 | openidea-plugin pack 与 openidea-plugin check 通过 |
| 安装包内容 | 仅 15 个运行必需文件，逐个与当前工作区字节一致；不包含 tests、fixtures、examples、.atlas、.git、.openidea、target、node_modules |
| 本机开发链接 | treedeep.atlas 仍指向当前项目目录，未改变宿主安装或其它插件 |

Rust 数量按各目标最终通过的结果累计，不描述为一次全套运行通过。首次运行的文件接收测试暴露了 MockHost 绝对/相对路径夹具差异；夹具改为使用 SDK Project.write_file 后，桥接 31 项及存储 1 项重新运行全部通过。调度失败测试通过占满真实的 16 个计时器配额覆盖，不依赖 Mock 未实现的权限拒绝。运行时代码在最终构建后未再修改。

边界回归覆盖：两种 API 的 JSON/SSE 完成、失败、拒绝和截断；完整或旧版 JSON 的手动接收；请求、项目、快照、引用和源码全文哈希校验；取消与重复结果；文件半写入；宿主回收 Wasm 后的接收恢复；上下文查询只读；调度失败、自动接收超时和源码刷新失败的暂停及手动恢复。两个独立只读复核未发现阻塞问题。

### 构件核对

- 本机开发包：dist/treedeep.atlas-0.1.0.oiplugin（未签名开发包）。
- 包大小：741,408 字节，约 724.0 KiB。
- 包 SHA-256：33de426b9355272c1fafe89ceac37286aa42515612f69cce6175e4afedbf0eb9。
- Wasm 大小：2,153,557 字节。
- Wasm SHA-256：79eaef5202d82b333f3633b1201f78634934c2a30843976ec594a133c21ff8aa。
- 文件清单与摘要审计：dist/package-audit.json。
- 本轮在 feat/atlas-v1 本地提交；未推送或合并分支。

测试使用 SDK MockHost、合成 HTTP/SSE 和隔离 Chrome，不读取真实模型密钥、不实际消耗模型请求。浏览器回归验证界面与桥接契约；它不等于某个真实第三方服务或 IDE Agent 已完成端到端验收。

## 使用方法

重新加载本机链接的 Atlas 插件，重新打开面板。已有任务可以在对应卡片点击“接收结果”，粘贴 Agent 输出的完整 JSON，点击“接收并保存”；源码与请求仍需有效。新任务会使用更新后的回传提示。

使用兼容 API 时，填写完整 /v1/chat/completions 或 /v1/responses 地址、模型名和密钥即可。现有 Chat 配置可继续使用。配置、回执、请求和分析结果仍归属当前项目 .atlas。
