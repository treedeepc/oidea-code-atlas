# Code Atlas MCP 第一阶段

第一阶段复用 OpenIDEA 内置 MCP Server，通过 Atlas 的 MCP Provider 向外部客户端提供项目状态、主动文件分析、符号查询和直接调用关系。解析继续使用现有多语言分析引擎；MCP 拥有独立的有界内存工作集，不进入画布会话的刷新、笔记保存、任务取消或归档流程。

本阶段使用现有公开 WIT / SDK，Atlas 的 SDK 基线保持 v0.1.60。宿主必须在启动插件时声明单项目根隔离能力 mcp.project-root-isolation.v1。缺少该能力时，atlas_status 仅报告隔离不可用，其他 MCP 调用均被拒绝。画布和菜单仍可使用。 即使 tools/list 中存在静态声明，插件也会在访问项目之前拒绝调用。OpenIDEA 0.1.60 和仅包含 fd7634536 的构建均未声明该能力。宿主实现见 [隔离补丁及能力声明](https://github.com/treedeepc/openidea/commit/92badb3389afb28a3c680534b3de78e379b7436c)。

## 1. 工具与范围

OpenIDEA 将插件 ID `treedeep.atlas` 转换为前缀 `treedeep_atlas__`。客户端通过 `tools/list` 获取实际工具名称及 Schema。

| 外部工具名 | 用途 | 主要参数 |
| --- | --- | --- |
| `treedeep_atlas__atlas_status` | 发现本次调用的项目 ID，检查私有 MCP 快照及覆盖状态 | 可选 `projectId` |
| `treedeep_atlas__atlas_analyze_file` | 解析指定磁盘源码，加入当前工作集，或切换工作集 | 必填 `path`；可选 `projectId`、`snapshotId`、`limit`、`offset`、`resetScope` |
| `treedeep_atlas__atlas_query` | 查询当前快照中的符号 | 可选 `query`、`kind`、`scope`、`language`、`exact`、`limit`、`offset`、`projectId`、`snapshotId` |
| `treedeep_atlas__atlas_get_callers` | 查询直接调用指定节点的上游节点及证据 | 必填 `nodeId`；可选 `projectId`、`snapshotId`、`limit`、`offset` |
| `treedeep_atlas__atlas_get_callees` | 查询指定节点直接调用的下游目标及证据 | 必填 `nodeId`；可选 `projectId`、`snapshotId`、`limit`、`offset` |

这五个工具均声明 `readOnly = true`、`destructive = false`。分析会更新私有内存缓存，不写源码、`.atlas`、插件全局存储或笔记，不向画布发送状态消息，不调度或取消界面中的分析任务。

已有工具继续保留：

| 原有工具 | 保留用途 |
| --- | --- |
| `treedeep_atlas__atlas_context` | 原 IDE Agent 阅读工作流中，读取用户已经发起的 AI 请求上下文 |
| `treedeep_atlas__atlas_submit` | 原 IDE Agent 阅读工作流中，校验并保存 AI 结果；仍声明为非只读工具 |

原有工具继续使用既有请求、授权和结果保存机制。本页的独立只读会话保证适用于五个源码工具。仅需要外部源码分析时，在宿主工具暴露设置中选择这五项即可。

目录分析、多层调用链、影响范围、路径查找、循环检测、Token 预算上下文和画布联动属于后续阶段。直接调用关系不等于全项目调用链分析。

## 2. 接入 OpenIDEA

连接方式依据已核查的宿主文档和源码：

- [OpenIDEA MCP Server](https://openidea.sh/zh/guide/mcp)，对应宿主仓库 `docs/zh/guide/mcp.mdx`。
- [OpenIDEA 插件 MCP 工具](https://openidea.sh/zh/plugins/guides/mcp)，对应 `docs/zh/plugins/guides/mcp.mdx`。
- stdio 分流和参数解析：`crates/ide-mcp/src/lib.rs`、`src-tauri/src/lib.rs`。

在包含单项目根隔离补丁的 OpenIDEA 构建中：

1. 打开需要分析的源码项目，加载当前 Atlas 开发构建。
2. 进入 **设置 › 智能体 › MCP › IDE 服务器**，启用 MCP Server 并应用，核对运行状态。
3. 在工具暴露设置中启用所需 Atlas 工具。
4. 优先使用宿主的 **复制 Stdio 配置**，将其填入外部客户端。
5. 客户端重新读取 `tools/list`，确认五个工具可见，再调用 `atlas_status`。

Windows 配置结构如下。可执行文件路径必须取自包含补丁的宿主构建，项目路径替换为实际被分析项目；示意路径不是本机已经完成连接的配置：

```json
{
  "mcpServers": {
    "code-atlas": {
      "type": "stdio",
      "command": "C:\\Path\\To\\PatchedOpenIDEA\\openidea.exe",
      "args": [
        "--mcp-stdio",
        "--project",
        "C:\\path\\to\\your-project"
      ]
    }
  }
}
```

`--mcp-stdio` 和 `--project` 是宿主已实现、文档已说明的参数。stdio 进程将请求转发给正在运行的 OpenIDEA Server，并从宿主数据目录的 `mcp/server.json` 取得连接信息；它不会自行启用 Server、加载 Atlas 或打开项目。`--project` 指向被分析项目，不是固定指向插件安装目录。

HTTP 客户端使用宿主的 **复制 HTTP 配置**。端点为 `http://127.0.0.1:<当前端口>/mcp`，请求携带宿主提供的 Bearer 身份认证。端口和令牌均以当前宿主配置为准，不把默认端口当作连接成功的证据，也不将令牌写入仓库。

宿主负责在已打开或已授权后台项目之间路由。HTTP 路由可由 `X-OpenIDEA-Project`、`?project=` 或宿主公共 `projectPath` 参数指定；这些属于宿主路由层。Atlas 的 `path` 只接受相对本次调用项目根的源码路径；`projectId` 用于核对当前调用，不能用它选择另一个项目。启动时的 `--project` 不是唯一权限边界。

## 3. 推荐调用流程

以下 JSON 为工具的 `arguments`。先发现项目，无需手工读取 `.atlas/manifest.json`。

### 3.1 发现项目

调用 `treedeep_atlas__atlas_status`：

```json
{}
```

冷启动结果包含实际 `projectId`，以及以下状态字段：

```json
{
  "snapshotId": null,
  "sourceKind": "disk",
  "stale": false,
  "currentSnapshotValid": false,
  "coverage": {
    "analyzedFiles": 0,
    "complete": false,
    "totalFilesExact": false
  }
}
```

这是字段形状示意，实际结果还包含项目、配置身份、发现数量和工作集限制。无快照表示尚未为 MCP 建立分析图，不表示项目没有符号。

### 3.2 主动分析文件

调用 `treedeep_atlas__atlas_analyze_file`：

```json
{
  "projectId": "<atlas_status 返回的 projectId>",
  "path": "src/service/user.rs",
  "limit": 40
}
```

返回 `nodes`、直接调用 `edges`、`snapshotId`、源码锚点、覆盖状态和实际读取路径。未指定 `resetScope` 时，新显式文件加入当前工作集；随后查询可使用工作集中的全部已分析文件。必要的包清单和 Rust 模块祖先作为有界上下文加入输入。

`path` 必须是受支持的源码文件，不接受任意配置、密钥或二进制文件。包清单仅用于分析上下文，其内容不会作为源码摘录通过查询接口返回。

### 3.3 查询符号

调用 `treedeep_atlas__atlas_query`：

```json
{
  "query": "UserService",
  "kind": "struct",
  "scope": "src/service",
  "language": "rust",
  "exact": true,
  "limit": 20,
  "offset": 0,
  "snapshotId": "<文件分析返回的 snapshotId>"
}
```

查询匹配名称或完整限定名，默认忽略大小写。`exact: true` 要求完整名称匹配；空 `query` 表示不按名称筛选。条件同时生效。`scope` 按路径段匹配，`src` 不会匹配 `src-old`。

`language` 使用现有语言 ID，例如 `rust`、`java`、`kotlin`、`python`、`typescript`、`javascript`、`csharp`、`cpp`、`objc`。使用返回的 `source`、`citation`、签名和包身份核对符号，不仅凭名称判断两个节点相同。

### 3.4 查询直接关系

将真实节点 ID 传给 `treedeep_atlas__atlas_get_callers` 或 `treedeep_atlas__atlas_get_callees`：

```json
{
  "nodeId": "<atlas_query 返回的节点 id>",
  "snapshotId": "<同一结果的 snapshotId>",
  "limit": 40
}
```

边始终使用 `from = 调用方`、`to = 被调用方`，调用方查询不会倒置边方向，自调用会保留。`source` 是调用位置锚点，`evidence`、`citation` 和 `confidence` 沿用分析引擎证据。

`candidate` 保持原值，不改写为 `resolved`。静态语法匹配不能证明动态分派、反射、运行时注册或全部条件编译路径的执行结果。另一端因图预算缺失时，`unavailableNodeIds` 显示其 ID，已有边不会被静默丢弃。

## 4. 磁盘源码、坐标与快照

五个工具使用 `Project::read_bytes` 读取已保存磁盘内容，要求 UTF-8。不会采用 `Project::read_file` 优先返回的未保存编辑器文本，也不依赖配置 AI 模型来完成静态分析。

| 公共字段 | 含义 |
| --- | --- |
| `projectId` | 当前宿主调用绑定的项目身份 |
| `snapshotId` | 私有图版本；冷启动无图时为 `null` |
| `analysisConfigId` | 当前分析设置身份 |
| `sourceKind` | 固定 `disk` |
| `lineBase` | 固定 `0`，源码行号从 0 开始 |
| `characterEncoding` | 固定 `utf-16`，列位置使用 UTF-16 计数 |
| `cacheHit` | 本次复用经过输入和设置核对的内存快照 |
| `stale`、`staleReason` | 当前缓存是否过期及原因 |
| `currentSnapshotValid` | 是否存在当前仍有效的私有快照 |
| `coverage` | 分析覆盖、发现下界、错误和限制 |
| `complete` | 第一阶段固定为 `false` |

源码锚点还保留内容哈希和分析配置身份。构建上下文、源文件或设置变化都可能改变快照，旧节点 ID 不能与新快照任意混用。

`atlas_status` 核对当前工作集的磁盘输入和设置，但不重新解析。已保留文件修改、删除或新增排除规则时，仍可报告 `stale: true`、`currentSnapshotValid: false`。此时快照 ID 和统计属于此前缓存，必须结合过期标记阅读。

对查询、直接关系和文件分析：

- 未提供 `snapshotId` 时，仍可读取的已保留文件发生变化，会重新读取并解析后返回新结果。
- 提供 `snapshotId` 时，快照已更换或淘汰返回 `STALE_SNAPSHOT`；当前快照的磁盘输入已变化返回 `STALE_SOURCE`，不会静默将下一页替换成新版本。
- 同一文件重复分析且输入、上下文和设置未变化时，可返回相同快照及 `cacheHit: true`。
- 原本不存在的构建清单后来出现，也参与重新核对，不只校验原来已经存在的源文件。
- 解析前后再次校验输入，检测处理中变化的源码并拒绝发布不一致结果。这不是全项目文件系统的原子快照。

## 5. 工作集、分页和恢复

### 工作集限制

MCP 限制独立于界面的累计分析与归档预算。更小的项目分析设置继续生效，提高界面累计预算不会提高以下上限。

| 项目 | 第一阶段上限 |
| --- | --- |
| 同时保留项目数 | 2 |
| 每项目保留图数 | 1 |
| 显式选择源码文件数 | 8 |
| 源码和必要上下文输入文件数 | 32 |
| 单输入文件 | 512 KiB |
| 输入总量 | 2 MiB |
| 图数据 | 4 MiB |
| 单工具结果 | 2 MiB |
| 每页 `limit` | 1–100，默认 40 |
| `offset` | 0–100,000，默认 0 |

缓存仅在插件运行时内存中，重新加载或淘汰项目后需要重建。旧 `.atlas` 归档不会被当作已恢复的完整索引。分析仍受宿主命令时限和 Wasm 资源约束。

超过单文件预算的可选 `Cargo.lock` / `Package.resolved` 会省略，并在 `coverage.limitations` 提供 `lock-context-omitted`，说明精确依赖版本可能无法解析；不会仅因过大的可选锁文件阻断小源码分析。显式目标、必要上下文及整体输入预算仍严格校验，不能认为所有超限输入都会被忽略。

### 分页

符号和关系查询返回 `total`、`offset`、`limit`、`nextOffset`、`truncated`，顺序稳定。后续页应携带第一页的 `snapshotId`。

文件分析同时返回两类列表：

- `nodes` 使用 `total` 和 `nextOffset`。
- `edges` 使用 `totalEdges` 和 `nextEdgeOffset`。
- 两类列表都以本次请求的 `offset`、`limit` 切页，可以分别继续请求；重复返回的另一类列表可按 ID 去重。
- 任一列表仍有后续页，文件分析结果的 `truncated` 就为 `true`。

分页 `truncated` 描述列表是否还有下一页；`coverage.complete` 描述项目覆盖是否完整。某次结果 `truncated: false` 不代表覆盖所有调用方。`limit` 只控制响应页大小，不缩小既定解析工作集。

### 切换或恢复工作集

需要第 9 个文件，或已保留文件被删除、排除时，用合法新目标切换范围：

```json
{
  "path": "src/service/another.rs",
  "resetScope": true,
  "limit": 40
}
```

`resetScope: true` 仅替换私有 MCP 工作集，不能与 `snapshotId` 同时使用。新范围校验或分析失败时保留旧缓存，不会先清空旧图。

该操作不取消画布任务、不清空画布、不修改笔记、配置或归档。成功后使用新返回的快照和节点 ID 继续查询。

## 6. 覆盖范围与旧查询兼容

第一阶段所有工具都保守返回 `coverage.complete: false` 和顶层 `complete: false`。即使已解析当前发现的少量文件，也没有完整持久化索引和完整运行时调用解析保证。

`coverage.totalFiles` 是宿主当前已发现且准入源码的数量下界，`totalFilesExact: false`、`inventoryComplete: false`。宿主索引可能仍在加载，或发现操作达到 10,000 条限制，不能据此证明全项目总数。

`coverage.analyzedFiles` 来自引擎成功处理的唯一源码文件计数 `sourceFilesAnalyzed`，对应 Rust 字段 `source_files_analyzed`。清单、目录及解析失败后保留的文件证据不计为成功分析。`inputFiles` 计实际输入，包括上下文；`readSourcePaths` 说明读取过哪些源码，均不能代替成功解析数。

空调用方列表只说明当前快照没有找到符合条件的直接调用方。调用方可能位于未选文件、解析失败文件或动态关系中；`coverage.errors` 和 `coverage.limitations` 继续说明这些限制。

`atlas_query` 保留原 `projectId`、`query`、`limit` 及节点主要字段，并增加可选筛选与分页：

- `projectId` 可省略；也可先发现后在后续调用中显式核对。
- UI 已有图且 MCP 尚无工作集时，可从 UI 图的源码路径准备独立磁盘图，保留旧查询便利性。
- 这里只复用路径选择，不采用 UI 未保存文本、不直接认定历史图为当前磁盘事实，不改变 UI 会话。
- UI 可选源码超过 8 个时返回 `ANALYSIS_REQUIRED`，由客户端显式分析相关文件。
- 冷启动尚无源码图的查询可返回空列表及不完整覆盖；直接关系查询需要先分析文件。

## 7. 路径与权限

Atlas 从本次 `Invocation` 获取项目，读取经过宿主 `Project` API。插件先验证相对路径，拒绝绝对路径、目录穿越、Windows ADS、保留设备名、尾点/尾空格及异常路径段，并遵守分析排除规则。

宿主单项目根补丁对实际读取执行规范路径约束，防止符号链接、junction 或附加内容根扩大本次授权根的范围。插件字符串检查和 `stat` 预检不能代替宿主读入时的规范路径检查。

文件选择仅覆盖支持的源码和必要构建上下文；常见凭据、密钥和敏感配置路径被拒绝。没有任意文件读取、任意命令执行、Cargo metadata 运行或网络请求接口。原本写在源码中的代码和注释仍可能作为证据返回给获准调用工具的客户端。

| 错误码 | 处理方式 |
| --- | --- |
| `NO_PROJECT` | 确认宿主已打开并路由到目标项目 |
| `PROJECT_MISMATCH` | 重新获取状态，核对当前调用项目 |
| `INVALID_REQUEST` | 检查字段、类型、范围及冲突的 `resetScope` / `snapshotId` |
| `INVALID_PATH` | 使用规范项目相对路径 |
| `FILE_EXCLUDED` / `SENSITIVE_PATH` / `UNSUPPORTED_SOURCE` | 选择当前规则允许的源码 |
| `ANALYSIS_REQUIRED` | 显式分析相关文件，建立工作集 |
| `NODE_NOT_FOUND` | 从当前有效快照重新查询节点 |
| `STALE_SOURCE` / `STALE_SNAPSHOT` | 重新分析，或用 `resetScope` 选择有效范围 |
| `SOURCE_LIMIT` | 缩小工作集或切换范围 |
| `RESPONSE_LIMIT` | 减小返回页或增加筛选 |
| `INVALID_ENCODING` | 当前磁盘源码必须为 UTF-8 |
| 宿主权限或执行限制错误 | 按实际权限、时间或资源原因处理 |

错误通过宿主 MCP 工具结果返回，插件文本保留稳定错误码。客户端应按错误码处理，不依赖自然语言措辞。

## 8. 验证记录

以下是 **2026-12-15** 在 Windows 上完成的验证。宿主补丁已提交为 `fd7634536`，分支为 `feat/atlas-mcp-root-isolation-20261215`。

| 层次 | 验证范围 | 结果 |
| --- | --- | --- |
| Atlas 原生库回归 | 包含纯查询、关系及既有模块 | 145 项通过 |
| 既有 Bridge 回归 | 原 UI、AI 请求和存储行为 | 80 项通过 |
| 按需依赖与覆盖统计 | 成功解析源码计数，失败文件证据不冒充成功 | 9 项通过 |
| 新 MCP 公开入口 | 冷启动、磁盘、过期、缓存、路径、恢复及 UI/任务/笔记隔离 | 19 项通过 |
| 原始编码与源码锚点 | BOM、shebang、CRLF、中文、emoji、UTF-16 坐标及原始内容哈希 | 1 项定向回归通过 |
| 宿主 ide-plugin 库 | 包含 3 项新增的项目资源、附加项目、真实 Windows junction 边界测试 | 46 项通过 |
| Wasm release 构建 | wasm32-wasip2，锁定依赖、离线构建 | 通过 |
| 外部 MCP HTTP | 真实 Runtime、WIT、MCP HTTP Server 和外部 PowerShell 客户端 | 47 项断言、27 个 JSON-RPC 请求通过 |
| 宿主 Clippy | ide-plugin 全部 targets，-D warnings | 通过 |
| Atlas Clippy | 库及本次相关集成测试，默认告警级别 | 执行成功；旧代码仍有 196 条告警，严格零告警门禁未达成 |

Atlas 原生验收合计 **254 项通过**，其中主回归 253 项、BOM 定向回归 1 项。另有 1 项既有真实用户项目测试因未指定真实项目环境而跳过。新增 MCP 模块和本次新增测试没有 Clippy 告警；现有解析器和 Bridge 的告警记录在 `target/mcp-clippy-final.jsonl`，不能把本次结果表述为整个仓库零告警。

### 最终组件及联调证据

组件路径相对于 Atlas 仓库：

`target/wasm32-wasip2/release/openidea_plugin_treedeep_atlas.wasm`

- 字节数：**45,963,150**。
- SHA-256：`5dcc3dc4808e83f771a5417eefb7eac3690b5fa9928ae49bb9169655d05c77aa`。
- 宿主工作树：`C:\Users\zhougm\Work\OideaProject\openidea-atlas-mcp-20261215`。
- 该工作树内的最终报告：`target/debug/atlas-mcp-smoke-612739b8f6cd4ea09c9153031e641944/report.json`。
- 同目录包含 `server.stdout.log`、`server.stderr.log`；报告与日志留在忽略的构建目录，没有写入凭据或提交到源码仓库。

HTTP 验证包括 Bearer 缺失返回 401、工具发现、Rust 双文件和 Python 主动分析、中文函数名往返、磁盘优先于未保存 buffer、筛选与分页、直接调用方向和证据、缓存、两种过期错误、项目/路径/junction/敏感路径/排除规则和 Schema 拒绝。整个过程没有创建 `.atlas`，没有改写 fixture 源码。

探针按 manifest 的只读声明发现 6 个工具，其中包含既有 `atlas_context`；本次 47 项断言验证本阶段五个源码工具，未把工具列表大小误写为 5。

### 固定压力输入

| 项目 | 最终实测 |
| --- | --- |
| 输入 | 一个 50,986 B 的 Rust 文件，含 1,000 个函数及函数间调用 |
| 文件分析接口总数 | `total=1001`、`totalEdges=401`，实际响应按页返回 |
| Wasm Runtime 分析 | 298 ms |
| 外部 HTTP 请求总耗时 | 723.8577 ms，含客户端解码和解析 |
| 后续精确查询 | Runtime 16 ms；HTTP 44.308 ms |
| Runtime 上限 | 5,000,000,000 fuel、5 秒、256 MiB；未通过 Task API 提升 |
| 关系字节预算 | `maxEdgeBytes=1048576`，观测值 `1050044` |
| 完整性 | `coverage.complete=false`、`engine.truncated=true`、`budgetExceeded` 明确返回 |

该样例验证普通调用预算内可以取得有界结果。关系数据达到字节预算后会截断，不能把 401 条边当成该源码全部调用关系。

### 重跑入口

宿主源码中保留可复跑工具：

- `crates/ide-plugin/examples/plugin_mcp_probe.rs`：真实插件 Runtime 和 MCP HTTP 服务。
- `crates/ide-plugin/examples/plugin_mcp_probe/host.rs`：真实磁盘 fixture HostApi。
- `crates/ide-plugin/examples/plugin_mcp_probe/smoke.ps1`：外部 PowerShell HTTP 客户端，显式按 UTF-8 发送和解析 JSON。
- `crates/ide-plugin/examples/plugin_mcp_probe/README.md`：完整说明。

在上述宿主补丁工作区中构建：

~~~powershell
cargo build -p ide-plugin --example plugin_mcp_probe --locked --offline
~~~

使用实际 Atlas 目录和新构建 Wasm 执行：

~~~powershell
powershell -NoProfile -ExecutionPolicy Bypass -File crates\ide-plugin\examples\plugin_mcp_probe\smoke.ps1 -PluginDir <Atlas目录> -Wasm <新Wasm路径>
~~~

脚本创建独立 fixture，启停自己的服务并输出报告位置，不打印 Bearer 令牌。最终已核验 discovery 文件删除、探针进程为 0、对应端口监听为 0。

### 当前桌面版本的边界

本次核查时，本机旧安装版 OpenIDEA 0.1.60 尚未开启 MCP Server。开发验证使用真实 `ide-plugin::Runtime`、最终 Wasm、WIT/sandbox 和 `ide-mcp::McpServer`，但项目 discovery、磁盘、buffer、settings 由隔离 fixture 提供；未覆盖完整桌面 `PluginHost` actor 生命周期、实时项目索引或用户当前安装版连接。

实际使用需要包含宿主隔离补丁的构建，并加载当前 Atlas 开发构建，再按第 2 节启用服务器及客户端连接。插件单独更新不能替代宿主边界修复。本次没有替换正在运行的 GUI，也没有发布到插件市场。

源码入口见 [MCP Service](../src/mcp/mod.rs)、[磁盘读取与准入](../src/mcp/source.rs)、[分析复用](../src/mcp/analyze.rs)、[覆盖状态](../src/mcp/status.rs) 和 [公开入口回归](../tests/mcp_integration.rs)。

## English summary

Phase 1 extends OpenIDEA's existing MCP Server with five read-only Atlas tools: status, file analysis, symbol search, direct callers and direct callees. Analysis uses saved UTF-8 disk bytes and the existing language engine. Its bounded memory graph is isolated from UI state, notes, running analysis tasks and persistent archives.

The host MCP single-root isolation patch is required; no new WIT or SDK API is introduced. Coverage remains explicitly incomplete. Pinned stale queries fail, unpinned queries may refresh, and status only checks freshness. Use `resetScope: true` to replace the private working set after reaching a limit or losing an input. Failed resets preserve the prior cache.

Validation passes 254 Atlas tests (253 in the main regression run plus one BOM/Unicode anchor test), all 46 host library tests, the release Wasm build and 47 external HTTP assertions across 27 JSON-RPC requests. One pre-existing conditional user-project test remains skipped. Host Clippy with warnings denied passes; Atlas still has 196 warnings in pre-existing code, with no warnings in the new MCP modules or tests. The final 1,000-function fixture completes in 298 ms of Runtime time under unchanged 5B fuel, 5-second and 256 MiB limits, while reporting the relation-byte truncation explicitly. Isolated Runtime validation does not establish that the user's installed GUI has been updated or connected.
