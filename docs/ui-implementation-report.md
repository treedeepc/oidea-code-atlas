# Atlas V1 阅读界面实施记录

日期：2026-12-11（本机时区）。本记录描述界面实现和实际执行的前端验证。完整插件构建、链接与 Rust 验证以主控交付记录为准。

## 交付与加载

运行入口是 web/index.html，相对引用 atlas.css、atlas.js、atlas-core.js、atlas-transport.js；web/icon.svg 供插件清单引用。页面没有 npm 运行时依赖、CDN、外部字体、网络资源或内置演示项目，无需前端构建即可作为 OpenIDEA 网页视图加载。Bun build 只检查语法与模块链接，检查产物位于临时目录。

测试文件为 tests/ui-core.test.js、tests/ui-fixture.js、tests/ui-browser-smoke.mjs。合成数据明确标为测试夹具，未放进 web/。主控生成的第三方许可证清单不属于前端运行依赖。

桥接依据为 openidea/docs/zh/plugins/guides/views.mdx、openidea/plugins/README.md 和实际网页视图示例。采用正式 window.openidea.postMessage/onMessage、saveFile/openFile、theme/onThemeChange，没有猜测内部 API。

## 已实现的阅读体验

### 总览与地图

总览展示工作区包、入口、节点和关系数量、阅读成果、分析覆盖、解析错误、截断和其它限制。没有图时显示真实空状态；独立打开静态页面会明确显示未连接宿主并禁用分析。ready、empty、loading、partial、stale、cached、error 均有可见状态。

地图支持搜索、节点类别和关系类别过滤、候选关系开关、选择、聚焦/返回、上下游、固定/隐藏、恢复隐藏、阅读路径、有向证据寻路和逐步高亮。候选调用有虚线和候选标识，手工阅读顺序缺少直接证据时不会绘成已确认关系。静态流程不冒充运行轨迹。

默认展开工作区项目、包和目标；外部依赖保留包节点并按需展开。源码栏展示包版本、实际来源、路径、哈希、快照、提交、features 和未保存标记。源码不可用时显示已有摘录并说明限制。外部库使用 Atlas 自有预览，原生编辑器打开按钮明确禁用。语义补充发送 definitions、references、implementations；实际授权或工具错误准确回显。

### 触控板与紧凑布局

针对用户本机反馈，普通 wheel 现在按 deltaX/deltaY 双向平移，支持像素、行和页单位。只有浏览器 pinch 产生的 ctrlKey 或显式 Ctrl/Command 修饰滚轮才缩放。WebKit gesturestart/change/end 按累计 scale 比例缩放；gesture 活动期间和结束后的短暂窗口忽略重复 ctrl-wheel，避免一次捏合放大两次。拖动、方向键平移、加减缩放、0 适应仍有效，提示与无障碍说明同步更新。

默认图采用确定性的层级网格，工作区和外部依赖分区，同层最多六列；大量依赖不会排成一条纵队。显式展开的外部包按局部层级展示。分区标题只是阅读辅助，不新增伪 GraphNode。

超过 18 个可见节点时，默认收起非当前的部分跨包连线，保留所选节点、阅读路径和适度结构关系。全部连线开关可恢复所有满足过滤的边，界面明确显示已绘制/可用连线数量，证据列表仍可访问原关系。展开或新图到达时尽量保留节点的屏幕位置。

旧版保存的 pan/zoom 不直接套用新网格。既有 ViewState.filters 使用 layout:compact-v2 兼容标记；缺少标记时首次适应画布，保留选择、路径、筛选。新视角保存后正常恢复，无需增加 Rust 模型字段。

### 笔记与阅读记录

笔记支持标题、正文、范围、状态、标签、署名、修订历史、历史源码摘录和显式版本关联。已有笔记的范围不能直接改写。迁移对话框展示双方来源、完整 SHA-256、快照、提交、features、校验和分析配置；新增关联不会抹掉旧绑定。

同源判定与 notes.rs 对齐：项目、包来源与身份、版本、校验、resolved、features、包内路径、符号/种类、源码哈希、分析配置及适用的 Git 提交均参与。全图 snapshotId 或行号变化本身不会让未变源码过期。已解析 registry/git 的 library-source 笔记可跨缓存目录，project-usage 仍限制项目范围。

阅读记录包含问题、摘要、候选修改、约束、验证线索、未解问题和完整来源引用。可加入当前节点或阅读路径，保存后继续阅读。视图单独保存和恢复。

草稿按项目/节点/笔记隔离保留；保存失败不清输入。提交后继续编辑时，仅当当前内容仍等于提交版本才清除未保存标记，晚到保存不会抹掉后续输入。阅读记录与视图也用提交指纹避免错清状态。

### AI 与导入导出

后端明确区分 host-agent、compatible-api、disabled，不自动选择提供方或模型。宿主协作显示已预填、等待回写，不将预填当作执行或完成。取消后的同一请求不会被晚到进度回退。saved:false 使用持续提示说明状态尚未落盘，不只写会被刷新覆盖的状态栏。

独立 API 的地址和模型由用户填写；密钥经单独 set-secret 进入宿主秘密服务，不进入项目配置、笔记或浏览器存储。测试使用内存宿主与假密钥，没有调用用户模型或读取真实凭据。

AI 记录和请求严格复用 bridge.analysis_family 的项目、精确包 ID/来源/版本/校验、路径、符号、种类范围，不再按 symbol+path 宽松匹配。当前/历史还检查完整同源判定、record.status、宿主 source.historical 与图快照，同路径的其它 fork、registry 或项目结果不会串读。

导出使用正式 saveFile，并说明宿主默认副本。导入支持 openFile 或粘贴、显式后端合并，显示真实 imported、skipped、conflicts、warnings。导入按 UTF-8 限制 8 MiB；大 JSON 仅显示前 4000 字符，完整内容仍提交，避免全量文本域阻塞。

## 桥接与文本安全

send 在发送瞬间强制捕获 projectId。select-node、open-source、semantic、expand-dependency、save-note、migrate-note、save-reading、save-view、ai-request 同时捕获 expectedSnapshotId，调用方不能用同名字段覆盖捕获的身份；初次 ready 无项目时例外。expectedRevision 继续约束存储并发，源码快照单独校验。

RequestGate 关联发送时项目、根路径、快照、所选节点与最新刷新请求。旧项目、旧节点、旧快照和较低存储修订不能覆盖当前阅读；旧快照写操作错误准确显示，草稿保留。宿主 focus-current 主动选择会在对应图可用后生效。

双向 transport-chunk 保留原 requestId。序列化消息超过 1 MiB 后按 UTF-8 边界切为最多 256 KiB 的片段，总计不超过 80 片/20 MiB；接收端最多四个并发传输、累计 20 MiB、30 秒过期。允许乱序和等同重复片；冲突重复、跨项目/请求混片、超量、嵌套及无效 JSON 拒绝。重组后仍经过业务身份校验，transferId 不构成授权。

源码、笔记、路径、AI Markdown 原文和错误都用 textContent/纯文本节点显示；SVG 使用 DOM API。没有 innerHTML、eval、远程脚本、localStorage、sessionStorage。桥接、版本、草稿、折叠、分片和来源隔离的关键逻辑有中文注释。

## 实际验证结果

- Bun 纯 JS：**36 项通过，0 失败，671 个断言**。覆盖图过滤/路径、24 依赖分区与不重叠、wheel、循环关系、有界显示、来源可移植性、AI 来源隔离、旧图排队写请求、异步归属、Unicode、安全文本和双向分片。
- 隔离 Chrome：**49 项通过，0 未捕获 JavaScript 错误，退出码 0，约 43.1 秒**。实际点击界面验证双向 wheel、ctrl-pinch、gesture 去重、24 依赖布局、全部连线、旧坐标自动适应、新视图恢复、修订/迁移、失败与晚到保存保留草稿、阅读摘要、显式 AI 配置/预填/取消、来源隔离、saved:false、密钥字段、正式文件桥、大文件预览与分片、390px 窄宽度和主题。
- Bun build 的浏览器模块语法/链接检查通过。
- 对 web 和 tests/ui* 执行 git diff --check 通过。

本机命令：

    /Users/zhougm/.bun/bin/bun test tests/ui-core.test.js

    ATLAS_PLAYWRIGHT_MODULE=/Users/zhougm/.agents/skills/gstack/node_modules/playwright/index.mjs \
    ATLAS_BROWSER_EXECUTABLE="/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" \
    /Users/zhougm/.bun/bin/bun tests/ui-browser-smoke.mjs

    /Users/zhougm/.bun/bin/bun build web/atlas.js --target=browser --outfile=/tmp/atlas-ui-validation.js

截图位于本机 /tmp/atlas-ui-qa/：empty.png、overview-light.png、dependencies-light.png、journal-light.png、map-dark.png、map-narrow.png。已查看截图确认布局；内容是明确标识的合成测试项目，不是用户项目分析证明，也不进入插件包。

## 验证边界和真实限制

- 自动化使用隔离 Chrome 与内存宿主，网络仅允许测试页面的 loopback 地址，不宣称真实模型执行或原生 OpenIDEA 全链路验收。WebKit gesture 去重逻辑经事件测试验证；真实 Mac 硬件捏合仍以本机实际使用结果为准。
- 画布最多显示 220 个节点，等价列表一次最多 1000 个；仍可通过搜索/聚焦访问全部匹配节点。证据一次显示前 100 条，源码预览最多 600 行，超限有提示。结构图不声明语义完备。
- AI 输出使用安全纯文本/Markdown 原文，不执行 HTML；静态流程不是运行回放。
- 未保存草稿只在当前页面内存中，关闭或重载 frame 后不保证恢复。保存后的数据进入项目 .atlas/；提供未保存提示及尽力而为的关闭提醒，不假称沙箱支持可靠的自动持久化。
- 外部原生跳转、语义查询、文件读取、Cargo、网络和秘密服务以宿主实际授权及实现为准，界面保留准确错误和自有预览边界。
