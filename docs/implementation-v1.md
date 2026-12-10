# Atlas V1 实现计划

- 授权：用户于 2026-12-11 明确“开始实现”，替代此前只设计阶段；已确认范围以 docs/atlas-design.md 0.7 的第14节为准。
- 工作目录：/Volumes/T-DATA/RustProjects/openide_plugins/treedeep-atlas
- 分支：feat/atlas-v1；基线：80cc047。
- 不实现：收费/激活/许可、插件和项目数据加密、课程计划、完整运行回放、全语言语义。
- 不远程部署、不推送、不修改OpenIDEA宿主；用户后续明确要求链接到本机 OpenIDEA，构建与检查通过后执行本地 link；需要宿主新增能力的部分应记录真实限制，不伪造可用性。
- 项目所有运行配置与成果只能在其 .atlas/；模型密钥使用宿主秘密服务。
- 本机Bun位置 /Users/zhougm/.bun/bin/bun，Rust目标wasm32-wasip2已安装。
- 插件SDK由现有Cargo.lock固定 v0.1.59，需以实际SDK编译验证，不把宿主内部方法当公开API。

## 全局接口与分工

公共数据定义见 src/model.rs（所有JSON采用camelCase）。修改公共字段要先协调，不能独立改名。
GraphNode.source 是完整版本锚点；图node ID不能作为笔记的唯一码。SourceAnchor的package/source/hash/snapshot必须一同保留。
静态“calls”未经语义验证须标candidate；明确unknown/truncated，不伪造全项目完整图。
UI所有代码/笔记/AI文本按纯文本或安全渲染处理，不能innerHTML拼入源码。不得加载CDN。
结构图默认仅展开工作区包/模块，外部依赖默认折叠。日常浏览保存状态不能污染源码扫描。
后端错误返回稳定code/message；前端有loading/empty/error/partial状态，长任务可取消。
为了并行效率，分开文件所有权；共同根中的Cargo.toml、model.rs、store.rs、docs由主控维护。

### Task 1: 数据契约与.atlas存储（主控）

维护 src/model.rs、src/store.rs、src/notes.rs（按需）、Cargo.toml、根级文档。
实现 Files trait 和 AtlasStore，公开接口：
- trait Files { fn read(&self,path:&str)->Result<Option<String>,String>; fn write(&self,path:&str,text:&str)->Result<(),String>; }
- AtlasStore::new(files:&dyn Files,project_root:&str)
- load()->Result<WorkspaceData,String>；不存在时返回有projectId的默认值，但不假报已保存。
- save(data:&mut WorkspaceData,expected_revision:u64)->Result<(),String>；读取最新manifest检查revision，受控路径和schema，单文件原子写由宿主负责。
- cache_graph(graph:&Graph)->Result<(),String>；load_cached_graph()->Result<Option<Graph>,String>。
- export(data:&WorkspaceData)->Result<String,String>；import(current:&mut WorkspaceData,bundle:&str)->Result<ImportReport,String>（明确合并/冲突，不丢原记录）。
笔记、阅读记录、分析结果按独立不可变记录文件写入，manifest最后更新；旧记录不物理删除。读取按清单，不能用find_files枚举被忽略的.atlas。
配置按 .atlas/config.toml，成果notes/reading/analysis，必要锚点snapshots，缓存cache，状态local。默认 .atlas/.gitignore 忽略全部。
验证：修订与显式新版本关联、同名同版本不同来源、历史内容丢失、脏源码、缓存重建、stale写入、损坏清单/失败保存、导出导入冲突。

### Task 2: Rust分析引擎（独立实现者，analysis/所有权）

公开 fn analysis::analyze(input:&ProjectInput)->Result<Graph,String>，纯函数，不直接读磁盘/执行Cargo。
输入files是主控/宿主已授权读取的项目相对文件；包含Cargo.toml、Cargo.lock和Rust文件，cargo_metadata可选是已经获得的JSON。
使用syn解析而非正则假装语义：工作区/包/target/模块/文件/类型/trait/impl/函数，文档与签名、范围、cfg与入口。
Cargo metadata存在时保留权威package id/source/manifest、依赖normal/dev/build/target/features；否则Cargo清单+lock只标declared/partial。
建立contains、声明/解析依赖、trait实现候选、语法调用候选/已确定局部关系；不同名/遮蔽/方法调用不能误认确定目标。
精确SourceAnchor hash/snapshot、完整包来源、相对path、UTF16range、未保存标记；不把包version当源码hash。
分析排除.atlas/.git/target/node_modules，文件与节点上限诚实统计；语法错误返回覆盖缺口和已有结构。
可另提供外部包已授权文件的分析入口（先协调签名）；不能自动扩大文件权限。
单独测试覆盖multi-crate、lib版本来源、cfg/macros、泛型/impl、Unicode定位、动态/歧义调用和截断。
只改src/analysis/及tests/analysis*.rs，不能改Cargo.toml、lib.rs/model.rs。依赖需要向主控提出。

### Task 3: 阅读界面（独立实现者，web/所有权）

打包静态网页 web/index.html、atlas.css、atlas.js 和可测试纯JS模块；不用CDN或网络依赖。
阅读工作区：项目总览/地图探索/阅读记录；结构地图可缩放平移、聚焦、返回、搜索/过滤、上下游、固定隐藏、路径；等价列表和键盘操作。
右栏源码/解读/笔记。节点选择显示版本来源，依赖默认折叠，历史笔记显示版本，修订不覆写锚点，迁移明确确认。
阅读摘要编辑（问题、候选修改、约束、验证线索、未解问题）、保存路径、恢复视图、导出导入。
AI后端配置明确host-agent/compatible-api/disabled；不替用户自动选模型，宿主预填与真实回写分开状态。
静态流程逐步高亮既有证据，标清源码讲解；架构/模式/随读学习操作使用统一AI命令。
桥接协议见下文。用真实空状态，不生成演示节点充当真实分析。可自带testfixture只用于测试不打包。
默认中文，清晰而紧凑的IDE工具界面，尊重宿主主题；布局适配窄侧栏和大视图，避免所有控件塞成表单墙。
验证纯JS状态、搜索/图过滤、过期结果、文本安全；有可用浏览器时真实交互验证。
仅改web/和tests/ui*，不改Rust或plugin.toml。

### Task 4: 宿主桥与AI（独立实现者，src/lib.rs、src/bridge.rs、src/ai.rs、plugin.toml所有权）

SDK Views + Plugin + Event/Mcp接口按实际公开API；views打包web资源id atlas，commands open/refresh/focus-current/export。
调用analysis纯函数和AtlasStore；当前ctx.project()绑定当前项目，外部lib不改变数据根。
读取有界项目Cargo和Rust文件，忽略.atlas；文件变更增量/失效更新、旧图快照判断，不把自己的保存事件当源码变化。
选择节点可读已验证源路径和open_location；LSP definitions/references/implementations补边时保留范围和上限。项目外库从授权Cargo缓存读取并自有预览，不能声称宿主原生跳转可用。
Cargo metadata只在用户明确启用时通过正式process:cargo运行，offline/locked避免下载或构建；无权限/无工具链保留清单模式与提示。
公开AI接口：默认宿主Agent协作（provider ID由用户选/填，不自动取内部目录）；预填+MCP工具查询/提交结构化结果，source/request/project校验和幂等，取消只终止Atlas接收。
可显式配置兼容 Chat Completions 或 Responses 的独立 HTTP 后端，读取host::fetch_stream/SSE和宿主secret，真实结果回传UI；不实际调用用户模型或读取凭据进行开发验收。
AI上下文严格基于选定节点/局部图与快照，输出引用已知source anchors；AI推断与源码事实分开，晚到结果不能覆盖当前版本。
错误与取消支持SDK约束；UI取消若不能中断blocking fetch应如实处理，优先采用短调用/定时推进或宿主任务取消机制。
权限按实际实现声明，project.read/write、editor.read、views/events等必需；net/process/agents/fs/secrets按需要可选并说明。
作者 TreeDeep <shushen@treedeep.cn>，官网https://treedeep.cn，版本0.1.0。正常包签名准备保留，不生成密钥不安装/发布。
使用MockHost进行真实桥接测试，不能只测试内部函数后宣称所有UI闭环。
只改指定Rust文件、tests/bridge*.rs和plugin.toml；别改model.rs/store.rs/analysis/web。

## UI消息契约

前端使用宿主正式 postMessage，发送 {requestId,type,payload}（requestId是UI请求关联，不是权限凭据）。
后端向atlas视图发送 {requestId,type,ok,data,error:{code,message}}。主动状态消息type=state或progress，不能丢项目归属。
state.data: {graph:Graph|null,workspace:WorkspaceData,projectRoot,capabilities,status,warnings:[]}.
操作：ready、refresh、select-node{nodeId}、open-source{nodeId}、semantic{nodeId,kind}、expand-dependency{packageId}、
save-note{noteId?,nodeId,title,body,status,tags,scope,author,expectedRevision,createdAt}、
migrate-note{noteId,nodeId,expectedRevision,createdAt}、save-reading{record,expectedRevision}、
save-view{view,expectedRevision}、save-config{config,expectedRevision}、
export、import{bundle,expectedRevision}、
ai-request{nodeIds,kind,question,createdAt}、ai-cancel{requestId}、set-secret{value}。
select-node响应data为{node,source:{text,path,range,available},notes,analyses}；其它持久化操作成功回state并新revision。
export响应data为{filename,content}，网页通过宿主支持的下载/保存方式导出；默认完整副本后端写.atlas/exports/。
所有失败返回准确状态，不清空输入；前端保留未保存编辑。
ai-request type kind: explain|architecture|pattern|learn|summary|flow，返回request状态与后续events/结果。
若接口发现SDK不支持某项先通知主控协调，不悄悄改变契约。

### Task 5: 整合、验证与交付（主控 + 独立复核）

逐模块测试，再全项目cargo test/clippy、wasm构建、openidea-plugin check/pack。
用至少一个真实Rust项目做只读分析验证和受控临时目录做保存恢复；不扫描或写入无关项目数据。
UI使用Bun测试和可用浏览器检查（不能取得UI时明确标未运行）。
审计包仅包含运行所需web/wasm、图标、必要文档与许可，排除tests/fixtures/.atlas/target。
更新README/CHANGELOG/设计阶段、实施记录和已知限制；记录真实测试结果，不宣称原生宿主缺失能力已实现。

## 实施中补充决定

- 用户要求关键代码使用合适的中文注释，已纳入数据层、分析、宿主桥与界面。
- 用户要求插件链接到本机 OpenIDEA；替代原先仅构建不链接的范围，仍不发布远程市场。
- 已完成基线保存及公共契约；存储/笔记、分析、宿主桥与界面分工联调，最终结果见 verification-v1.md。

## 最终完成记录（2026-12-11）

全部五项实施工作已完成并整合；最终结果详见 [verification-v1.md](verification-v1.md)。本地实现保留于 feat/atlas-v1 分支，未执行远程发布或推送。

用户实机反馈已纳入交付：普通触控板双指滑动改为横纵平移，捏合及 Ctrl/Command 加滚动保留缩放；工作区与外部依赖分区、多列布局，提供“全部连线”开关；旧视角首次自动适应并保留选择和阅读路径。

最终消息契约补充：除 ready 外，所有前端请求必须携带 projectId；涉及源码的操作同时携带发送时 expectedSnapshotId。正文编辑的历史阅读记录只可保留旧锚点，不能借此增加或替换来源。双向消息对超过 1 MiB 的载荷自动分片，以支持 8 MiB 工作区导入导出。

最终验证：63 项 Rust 测试、严格 Clippy、格式检查通过；36 项前端测试（671 个断言）、49 项浏览器检查通过，0 个未捕获 JavaScript 错误。实际源码只读分析成功且明确展示预算截断；Wasm release 构建、封包及归档检查通过。

开发包 652.6 KiB，仅包含 15 个运行/说明/许可文件。已核验包成员与当前文件字节一致。用户授权的本机链接已经完成并再次确认指向当前项目；旧 Atlas 网页 frame 重开后执行新脚本。

独立复核的问题已关闭：项目与快照绑定、AI 来源隔离、多项目定时器、失败状态修订同步；保存失败提示改为持续显示。代码具备合适的中文注释。真实模型调用、硬件捏合与宿主全流程实机验收边界在验证记录中单独说明。

## 后续交互增强

初始实现提交 bbc663c 后，用户追加节点拖动/格式化、独立窗口和单击源码联动。具体实现、宿主版本限制与验证结果见 [地图交互与独立窗口更新](interaction-update-2026-12-11.md)。
