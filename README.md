# TreeDeep Atlas

**用于读懂真实项目的源码阅读工作区。** 以项目地图建立方向感，沿源码关系阅读具体实现，保存与源码版本绑定的学习笔记，并通过 AI 辅助解释架构、设计模式与开发维护问题。

公共模型面向多语言，当前实现以 **Rust** 为范围。收费、商业许可、激活、代码加密和项目数据加密均不属于第一版。

## 使用流程

1. 在 OpenIDEA 中打开 Rust 项目，执行 **Atlas：打开源码阅读工作区**。
2. 点击“分析项目”，查看总览、入口与分析边界。
3. 在“地图探索”中搜索符号，展开模块、聚焦节点、查看上下游或加入阅读路径。
4. 单击地图节点或左侧源码导航，只在 Atlas 中选择并预览源码；双击、Enter 和展开层级也不会打开编辑器。需要定位时，右键节点并选择 **跳转 Source**。右栏保留源码预览、解释、架构分析、模式分析与随读学习。
5. 给节点添加笔记，将路径整理成开发/维护阅读摘要；保存视图后可恢复阅读位置。
6. 通过导出保留可迁移的完整阅读成果，或显式导入其它项目的成果。

也可以在项目树、文件标签或 Rust 源码正文右键，选择 **Atlas：分析当前**。项目树支持单个 Rust 文件、目录以及 Cargo 包（包目录或 Cargo.toml）；源码正文使用本次右键编辑器的文件。起点取实际右键目标，即使另一个编辑器正在阅读其它源码也不会选错。

文件、目录和包都采用范围内源码的直接上下游关系。目录/包先显示范围内文件，逐个展开符号；同名前缀目录不会混入。大项目会优先为当前范围保留结构和调用边，再补依赖关系。范围为空、被排除或限制不足会明确提示，不把全图当成成功结果。首次打开和已打开 Atlas 采用同一条范围命令，回放不会重复覆盖用户后续选择。

文件关系按“上游调用与引用方—当前文件及其符号—下游调用与依赖”排布，默认展示直接关系。目录包含关系不参与上下游扩散，无关文件不会因共用项目根进入视图。折叠文件时保留汇总连线，展开后回到真实函数端点；点击邻居阅读不会改变起点，主动聚焦另一文件可继续向外阅读。上游/下游按钮始终围绕当前文件或目录/包范围，重复点击恢复双向。返回可恢复进入前的地图，格式化只恢复当前布局。

地图操作：Mac 触控板双指上下左右滑动用于平移，捏合用于缩放；Ctrl / Command 加滚动也可缩放。默认使用紧凑分层与依赖网格布局，大图先呈现选中范围的关联，可开启“全部连线”。布局升级首次适应画布，同时保留选择与阅读路径。

节点可直接拖动，连线随位置更新；拖动不会误触编辑器跳转。点击“格式化”清除手动位置、恢复自动布局并适应画布，保留筛选、选择、笔记和阅读路径。通过“保存视图”将手动位置一起存入当前项目的 .atlas，重新打开时恢复。

“独立窗口”请求宿主将 Atlas 移到原生工具窗口，“停靠回主窗口”请求恢复停靠；需要宿主的可选 ide.commands 权限及相应窗口动作。安装版 OpenIDEA 0.1.59 的发布源码尚未提供独立窗口动作，较新源码构建已提供；以实际动作是否存在判断，不能仅看应用版本号。旧宿主会显示不支持提示，不会把内部浮动面板当成独立窗口。成功响应表示宿主接受了切换请求，原生窗口的最终创建由宿主负责。

本地联调可运行 `openidea-plugin link .`，随后在 OpenIDEA 的设置 → 插件中加载变更；`openidea-plugin links` 可核对链接目录。

插件不会使用演示节点冒充当前项目。未发现源码、权限不足、语言服务不可用、分析被截断或旧源码已变化时，界面应呈现对应状态。

左侧“源码导航”按真实层级展示项目源码，第三方依赖单独分区并默认收起。节点同时展示类型和适当的路径、版本信息；各类型的颜色在地图和导航中保持一致，文字标签继续保留。点击一条连线可同时突出它连接的两个节点，查看关系方向；图例和统计位于画布外，避免遮挡节点。

两侧分隔条可以拖动：导航范围 220–440px，详情范围 300–720px，默认分别为 260/380px。宽度随视图保存；窄窗口只临时调整排布，扩大后恢复偏好。

阅读侧栏头部的图钉用于固定：默认未固定，选择节点时展开，点击画布空白时收起；固定后持续展开。平移画布、拖动节点和点击连线不会误收起，已选节点与未保存笔记保留。固定偏好随项目视图保存。

“最大化画布”让地图占满 Atlas 可用界面，暂时收起外围栏，点击退出或按 Escape 恢复先前布局；这与“适应地图”的缩放操作相互独立。最大化发生在 Atlas 工具窗口内部，不依赖宿主的原生独立窗口功能。


界面样式约束见 [Atlas 界面样式约定](docs/ui-style-guide.md)。控件默认使用统一的32px高度，保持宿主主题、字号和键盘焦点；标签页、提示与列表采用克制的平面状态。

工作区采用紧凑工具栏：项目名称与路径同排，统计和图例按空间并排，节点操作与缩放共用底栏；画布直接接到分隔线，减少重复留白。阅读栏常显短名称、路径/行号、包版本及源码指纹，完整来源在“来源与版本”中展开。源码的“签名与文档”默认收起，真实代码优先显示；未保存、历史快照和读取错误仍有可见提示。

## 地图与 Rust 分析

使用 syn 解析包、构建目标、模块、类型、trait、impl、函数/方法、常量与宏等结构。Cargo 清单和锁文件用于发现依赖；用户明确启用 Cargo metadata 后，可以使用本机已缓存的解析信息补充准确包身份和依赖关系。

结构包含、元数据确认的依赖与语言服务返回的关系保留证据；仅靠语法得到的调用或实现关系标为候选。动态派发、复杂宏、条件编译及未发现文件的缺口明确记录，不把静态结构图描述为完整运行时调用图。

函数之间的调用边从调用者指向被调用者。外部依赖关系从真实使用者出发；折叠源码时可投影到对应可见祖先，同时保留原始来源。Cargo 清单声明和锁文件包间依赖独立标记，锁文件记录不等同当前平台与 features 的实际激活结果。

第三方依赖默认折叠。其内部源码只在具备来源信息且宿主允许读取对应 Cargo 缓存时按需加载；外部源码在 Atlas 内预览，宿主原生编辑器能否打开仍受宿主项目边界限制。

图数据、源码摘录、查询结果与消息传输有容量上限。较大项目优先局部阅读，覆盖信息说明未分析或截断的范围。

## 笔记与项目数据

所有项目配置和学习成果保存在当前被阅读项目根的 .atlas/ 中；浏览外部库不会改变保存目录。默认生成 .atlas/.gitignore，避免将私人阅读记录和缓存自动提交。

笔记同时保留正文修订、源码来源、版本、内容指纹及摘录。源码变更后，需要明确确认迁移；旧绑定和旧正文继续保留。相同包名/版本但不同来源不会自动匹配。库源码学习笔记可以在显式导入后按精确来源复用，项目使用笔记保留原项目语境。

保存使用版本清单和不可变记录。过期修订、损坏数据和写入失败会报错并保留已有成果。宿主没有跨文件事务与跨进程锁，多窗口同时编辑同一份项目数据仍需避免。

详细格式、容量和恢复行为见 [项目数据格式与恢复](docs/storage-format.md)。

## AI 接入

| 模式 | 配置 | 行为 |
| --- | --- | --- |
| IDE Agent 协作 | 在设置中选择内置 Agent 选项或填写自定义 provider ID | 创建带源码上下文的待发送任务；用户发送后通过 MCP 或项目派生文件回写，也可接收已经生成的 JSON 回复 |
| 兼容 API | 填写基础地址或完整 /chat/completions、/responses 端点，以及模型和密钥 | 基础地址默认使用 Chat Completions；完整端点按对应协议发送，支持流式及一次性 JSON 回复 |
| 停用 | 选择 disabled | 保留本地地图、源码阅读、笔记和记录能力 |

宿主公开接口创建的是待发送任务，不代表模型已经开始执行。Atlas 的取消操作会阻止继续接收该请求的结果，不会假称已经取消宿主 Agent 自身的任务。

这里复用的是 IDE 设置 → Agents → Coding Agents 中配置的 Agent。内置选项包括 Claude Code（claude）、Codex（codex）、DeepSeek Harness（deepseek-harness）、OpenCode（opencode）和 Hermes Agent（hermes）；自定义/复制实例可填写其实际 ID。这些是已核实的内置标识，不是自动扫描得到的安装或登录状态。公开插件 API 暂不提供 Agent、模型和模式列表。

选择“IDE Agent 协作”后，无需另外填写 Atlas 的兼容 API 密钥。选中节点并点击“在 IDE Agent 中解读”，在 IDE 新任务中选择模型、模式和权限并发送。优先通过 Atlas MCP 工具回写；工具不可用时，仅写入当前请求的 .atlas 专用结果文件。任务卡可“检查结果”或“接收结果”，已输出在聊天中的 JSON 无需再次调用模型。创建任务本身不代表执行或结果已保存。

兼容 API 密钥使用宿主秘密服务，.atlas/ 中只保存秘密名称。后端不会在失败后自动切换，也不会自动选择用户未配置的模型。源码在用户主动发起相应 AI 操作后才进入该后端的上下文。

API 地址支持以下写法；基础地址保留已有前缀，默认补齐 Chat Completions 路径：

| 填写的地址 | 实际请求地址 |
| --- | --- |
| https://api.deepseek.com | https://api.deepseek.com/chat/completions |
| https://provider.example/v1 | https://provider.example/v1/chat/completions |
| https://provider.example/custom/v1/chat/completions | 保留完整地址 |
| https://provider.example/v1/responses | 保留完整地址，使用 Responses 协议 |

首次请求某个域名还需要 OpenIDEA 的网络权限。若宿主在发送前拒绝该域名，任务显示“等待网络授权”，此时尚未发送到模型。点击卡片中的 **打开授权入口**，在 IDE 动作搜索中输入并执行 **Atlas：授权并继续 AI 解读**。该原生命令只处理当前项目等待授权的请求；有多个请求时先选择一项，再由宿主确认域名权限。动作搜索不能自动预填；若插件无权打开它，也可从 IDE 自己的“查找动作”入口执行同名命令。

授权通知作为辅助入口，只投递到当前操作窗口；宿主的通知设置可能让它不弹出或不记录，所以提交成功不等于弹窗已显示。卡片中的“通知中心”显式切换宿主通知面板，“插件权限”打开本插件权限页。若未启用按域名询问网络访问，或曾拒绝该域名，请在宿主权限页核对后再次执行授权命令。Atlas 不会自行批准权限、修改授权记录或在恢复页面时重发；取消、来源过期或配置变化后，需要重新发起解读。

如果请求已发送后遇到其它域名的重定向权限错误，会作为失败显示，不进入“尚未发送”的可续发状态。域名授权仅解决网络访问；模型名、密钥和提供方支持的协议仍需按提供方文档配置。DeepSeek 基础地址及 Chat Completions 用法参见 [官方调用说明](https://api-docs.deepseek.com/)。

AI 结果保留项目、请求、图快照和来源引用。过期、取消、未知引用以及冲突的重复结果不会覆盖已有分析。架构和设计模式解释属于需要结合源码复核的分析，不保证还原作者全部意图。

解读正文默认使用 Markdown 预览，支持标题、列表、引用、行内代码、代码块、表格和任务列表。代码块与宽表格在各自区域滚动；已有解读重新显示时即可使用预览，无需重新调用模型。原始 Markdown 及源码版本绑定保持不变。网页链接经用户点击后由宿主打开。

## 开发与验证

依赖 Rust、wasm32-wasip2 构建目标及与 OpenIDEA 对应的 openidea-plugin CLI。当前 Cargo.lock 锁定 v0.1.59 SDK，插件要求公开 API 1.22 及以上的兼容宿主。

~~~sh
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
bun test tests/ui-core.test.js
openidea-plugin build
openidea-plugin check
openidea-plugin pack --out dist/treedeep.atlas-0.1.4.oiplugin
~~~

本地链接交付前端修改时，需同步递增 plugin.toml、Cargo.toml 及 Cargo.lock 中 Atlas 自身的版本，再构建和打包。OpenIDEA 0.1.59 使用插件版本生成链接页面及相对资源的地址；同版本重编译 Wasm 会保留已打开的旧页面，资源还可能命中长期缓存。版本更新让宿主切换到新的页面地址，使网页与后端协议一起更新。

只读分析真实项目：

~~~sh
cargo run --locked --example inspect -- /path/to/rust-project
~~~

该入口不会写入被检查项目，也不会运行项目代码或调用模型。带 --graph 时向标准输出完整图 JSON，供开发期验收使用。

目录分工：

| 目录/文件 | 职责 |
| --- | --- |
| src/analysis/ | Rust 与 Cargo 结构分析、来源范围和覆盖信息 |
| src/model.rs | 多语言关系图与版本化阅读数据契约 |
| src/notes.rs | 笔记修订、同源判断和显式迁移 |
| src/store.rs | .atlas/ 版本清单、记录校验、导入与导出 |
| src/bridge.rs | 宿主项目/编辑器/语义能力与网页消息桥 |
| src/ai.rs、src/ai/ | AI 上下文、流式接入与 MCP Schema |
| web/ | 无 CDN 的静态地图阅读界面 |
| tests/、examples/ | 开发验证，不作为运行依赖 |
| docs/ | 设计、实施和验收记录 |

核心逻辑使用中文注释说明设计原因、版本身份、权限边界与失败恢复。测试和示例属于源码仓库；安装包应只包含运行所需 WASM、静态资源、Schema、图标和说明文件。

第三方依赖声明与原始许可文本随包保存在 [third-party-notices.txt](web/third-party-notices.txt)。

## 文档

- [产品与架构设计](docs/atlas-design.md)
- [V1 实现计划](docs/implementation-v1.md)
- [项目数据格式与恢复](docs/storage-format.md)
- [地图交互与独立窗口更新](docs/interaction-update-2026-12-11.md)
- [当前范围分析、阅读交互与 API 授权修复](docs/current-scope-update-2026-12-11.md)
- [版本说明](CHANGELOG.md)

作者：TreeDeep

邮箱：shushen@treedeep.cn

官网：[https://treedeep.cn](https://treedeep.cn)

## 官方参考文档

- [quickstart](https://openidea.sh/zh/plugins/quickstart)
- [architecture](https://openidea.sh/zh/plugins/architecture)
- [manifest](https://openidea.sh/zh/plugins/manifest)
- [capabilities](https://openidea.sh/zh/plugins/capabilities)
- [lifecycle](https://openidea.sh/zh/plugins/lifecycle)
- [commands](https://openidea.sh/zh/plugins/guides/commands)
- [language-features](https://openidea.sh/zh/plugins/guides/language-features)
- [diagnostics](https://openidea.sh/zh/plugins/guides/diagnostics)
- [views](https://openidea.sh/zh/plugins/guides/views)
- [file-actions](https://openidea.sh/zh/plugins/guides/file-actions)
- [run-targets](https://openidea.sh/zh/plugins/guides/run-targets)
- [indexing](https://openidea.sh/zh/plugins/guides/indexing)
- [database](https://openidea.sh/zh/plugins/guides/database)
- [mcp](https://openidea.sh/zh/plugins/guides/mcp)
- [testing](https://openidea.sh/zh/plugins/testing)
- [packaging](https://openidea.sh/zh/plugins/publishing/packaging)
- [marketplace](https://openidea.sh/zh/plugins/publishing/marketplace)
- [self-hosted](https://openidea.sh/zh/plugins/publishing/self-hosted)

本轮 AI 回写与双协议说明：[ai-roundtrip-responses-2026-12-11.md](docs/ai-roundtrip-responses-2026-12-11.md)。
