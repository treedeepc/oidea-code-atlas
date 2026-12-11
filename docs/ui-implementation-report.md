# Atlas V1 阅读界面实施记录

日期：2026-12-11（Asia/Shanghai）。本记录描述界面实现和实际执行的前端验证。完整插件构建、链接与 Rust 验证以主控交付记录为准。

## 交付与加载

运行入口是 web/index.html，相对引用 atlas.css、atlas.js、atlas-core.js、atlas-transport.js、atlas-markdown.js 和 vendor/marked.esm.js；web/icon.svg 供插件清单引用。Marked 18.1.1 的原版 ESM 固定随包分发，许可证在 web/third-party-notices.txt。页面部署无需 Node/npm 进程、CDN、外部字体或内置演示项目，无需前端构建即可作为 OpenIDEA 网页视图加载。Bun build 只检查语法与模块链接，检查产物位于临时目录。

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

旧版保存的 pan/zoom 不直接套用新网格。既有 ViewState.filters 使用 layout:compact-v2 兼容标记；缺少标记时首次适应画布，保留选择、路径、筛选。新视角保存后正常恢复。手工坐标与面板宽度分别通过 nodePositions、panelWidths 字段保存；缺失字段的旧数据兼容加载。

### 导航、连线与面板交互（12 月 11 日更新）

左栏改为“源码导航”，项目源码与第三方依赖独立分区。导航按真实父链排序，不再依赖分析结果数组的顺序；路径、版本、中文类型与统一 SVG 图标共同说明节点。外库分区初始收起，搜索或类型筛选会显露匹配节点；分区折叠不会修改地图结构或写入伪 contains 关系。未知节点种类仍可阅读，不因新语言类型而消失。

已展开的函数/方法之间默认显示调用边，包括跨文件调用；结构、调用和依赖使用独立颜色，候选关系仍为虚线。外库来源被折叠时，仅投影到真实且可见的祖先，保留原始 sourceEdges 和来源证据；旧缓存的根节点到外包伪 contains 不再进入视图。

点击连线可同时高亮关系和两个当前显示端点；上方单独一行显示方向、关系种类、确认状态及聚合数量。点击带固定 14 个屏幕像素，在缩小后仍可命中；选线不更改所选源码节点、不打开宿主编辑器。空白点击、Escape、显式取消或过滤移除该边时清除高亮。关系线支持键盘 Enter/空格激活，重绘后保留焦点。对同排且中间有节点的连线，采用上方通道避免被卡片遮挡。

节点拖动按当前缩放反算图坐标，保留抓取点偏移并即时更新连线。屏幕 5 像素阈值区分点击与拖动；取消、失去捕获、窗口失焦会回滚未完成拖动。格式化仅清空 nodePositions 并适应画布，保留阅读路径、笔记草稿、展开/过滤/固定等上下文。工作区源码节点单击发送选择和编辑器定位；其它状态恢复、展开和拖动不误触导航。

两侧分隔条可独立拖动，支持左右键、Home/End、Escape 取消和双击恢复默认。panelWidths 保存的是用户偏好：导航默认 260、范围 220–440；阅读栏默认 380、范围 300–720，单位为 CSS 像素。桌面可用空间不足时，临时收缩显示值以留出约 320 像素地图；窄屏堆叠或替换布局隐藏无效分隔条。响应式变化不覆盖偏好，窗口变大后恢复；旧数据和 loading/部分图都不会丢失已保存宽度。

统计、图例、选中关系与缩放操作改为正常布局中的独立区域，不再绝对定位覆盖画布。按钮/输入框统一约 32 像素高度，图标约 16 像素，常用说明与源码文本提升至 11–12 像素层级；窄窗口操作栏自然换行。主按钮 hover 不再被通用背景规则覆盖，浅色宿主蓝与深色主题均验证对比和焦点。

独立窗口/停靠入口仅调用正式 set-window-mode 请求，界面只说明“已请求”。收到 WINDOW_MODE_UNAVAILABLE 后，使用中性提示说明当前 IDE 缺少能力，仅禁用独立窗口入口并给出标题说明；停靠入口和其它功能继续可用。权限错误仍准确显示。IDE Agent 提供已核实的 claude、codex、deepseek-harness、opencode、hermes 输入提示，同时保留自定义 ID，不宣称自动探测安装或登录。

### 工作台视觉与控件统一（最终精修）

按照用户最新要求，结合官方 frontend-design 与本机 frontend-design-direction、design-system Skill 调整为日常读代码的 IDE 工作台；统一规范见 ui-style-guide.md。保留现有品牌图，不引入第三方 UI 依赖或外部字体。顶部工作区标签和右侧阅读标签改为平面文字标签，选中仅用 600 字重与浅中性背景，不再使用圆角卡片、彩色粗底边或装饰性外框。显式移除浏览器/WebKit 按钮外观、渐变和阴影；焦点轮廓保留。

Toast 使用中性表面、1 像素边框、小圆角和轻阴影；移除左侧粗色条。节点/记录选中态、普通提示及覆盖信息同样移除彩色侧边。错误仍有清楚的文字语义。界面说明使用宿主无衬线字体；源码、符号和路径保留等宽字体，减少英文大写装饰标签及重复胶囊边框。

单行按钮、输入框、下拉框、文字动作和图标按钮共同使用 control-height：默认 32 CSS 像素，宿主增大字号时按同一规则增高。常规实体控件使用 4 像素圆角、细中性边框；文本标签与导航动作不套圆角卡片。下拉保留原生键盘语义，使用统一 16 像素箭头；复选框视觉尺寸 16 像素，命中与文字行至少 32 像素，保留焦点、禁用及强制颜色模式。Textarea 使用同一边框与内距规则。Hover/focus 不改变控件尺寸。

### 地图过期状态恢复

STALE_SOURCE 表示项目分析图需要更新，不能据此断言所选文件本身已变化。前端对此错误发起一次有界 refresh；当前选择返回 historical/不可用且全图状态为 stale 时使用同一恢复入口。恢复后即使 snapshotId 未变，也重新读取仍存在的当前节点预览。自动恢复只进行分析与只读预览，不重放 AI、笔记保存、版本迁移或编辑器打开操作；问题、草稿、阅读路径和视角保留，并提示用户再次发起原操作。

刷新、重取预览再次失败时停止自动链路并保留可见提示；项目/根路径/源码快照归属仍受原请求门控约束。同轮已经在途的旧错误不会造成连续刷新。同节点、同快照的预览也按最新 select-node 请求门控，旧成功历史摘录与旧错误都不能晚到覆盖新预览；等待已有 ready/refresh 时绑定实际请求 ID，超时后结束恢复状态。匿名定时更新只清理自身的源码过期提示，不清除其它操作错误。查看旧笔记的历史绑定本身不会触发地图刷新，源码与版本保护没有放宽。

### 笔记与阅读记录

笔记支持标题、正文、范围、状态、标签、署名、修订历史、历史源码摘录和显式版本关联。已有笔记的范围不能直接改写。迁移对话框展示双方来源、完整 SHA-256、快照、提交、features、校验和分析配置；新增关联不会抹掉旧绑定。

同源判定与 notes.rs 对齐：项目、包来源与身份、版本、校验、resolved、features、包内路径、符号/种类、源码哈希、分析配置及适用的 Git 提交均参与。全图 snapshotId 或行号变化本身不会让未变源码过期。已解析 registry/git 的 library-source 笔记可跨缓存目录，project-usage 仍限制项目范围。

阅读记录包含问题、摘要、候选修改、约束、验证线索、未解问题和完整来源引用。可加入当前节点或阅读路径，保存后继续阅读。视图单独保存和恢复。

草稿按项目/节点/笔记隔离保留；保存失败不清输入。提交后继续编辑时，仅当当前内容仍等于提交版本才清除未保存标记，晚到保存不会抹掉后续输入。阅读记录与视图也用提交指纹避免错清状态。

### AI 与导入导出

后端明确区分 host-agent、compatible-api、disabled，不自动选择提供方或模型。IDE Agent 按钮恢复为“在 IDE Agent 中解读”，兼容 API 保留“AI 解读”，关闭状态为“AI 已关闭”；说明“将所选代码和问题带入新任务，请在 IDE 中确认后发送”；交接后显示“已交给 IDE Agent”，明确尚未收到结果，Agent 对话结束也不代表 Atlas 已收到回传；不把任务交接当作执行或完成。取消后的同一请求不会被晚到进度回退。saved:false 使用持续提示说明状态尚未落盘，不只写会被刷新覆盖的状态栏。

独立 API 使用“模型 API 地址”标签，说明支持 /v1/chat/completions 与 /v1/responses，并由后端按地址选择协议；前端保留通用 HTTP(S)、模型名称和无内嵌凭据校验，不限定单一路径。地址和模型由用户填写；密钥经单独 set-secret 进入宿主秘密服务，不进入项目配置、笔记或浏览器存储。测试使用内存宿主与假密钥，没有调用用户模型或读取真实凭据。

每张交接任务卡展示问题、创建时间、短任务 ID，并提供“检查结果”和“接收结果”。前者发送 ai-check-result，只消费后端 resultCheck 的 accepted/missing/pending 与完整状态；不读取任意文件、不自行推断 Agent 是否结束。可选 hostAgent.contextReceived 只说明 Atlas 上下文已被读取；hostReceivers.paused 说明自动检查已暂停，不把任务标为失败。旧请求缺少这些可选字段仍可手动接收。

“接收结果”使用专用弹窗，明确展示原任务 ID、原快照和问题。JSON 原文按 UTF-8 限制 1 MiB，只做空文本及体积预检，JSON、引用和源码身份交由后端验证。提交 ai-import-result 时绑定 projectId、原 requestId、resultText、当前 expectedRevision，不以当前选中节点重建来源，不加入强制当前 snapshot 的通用操作集合；后端仍拒绝旧源码请求，本轮未开放历史结果写入。成功的完整 state 必须包含已完成任务和落盘解读，才关闭对应弹窗并提示保存成功；错误保留原文，修正输入后局部校验提示同步更新。不同项目/任务的接收草稿在页面内存中隔离，晚到响应不关闭另一任务的弹窗。

AI 记录和请求严格复用 bridge.analysis_family 的项目、精确包 ID/来源/版本/校验、路径、符号、种类范围，不再按 symbol+path 宽松匹配。当前/历史还检查完整同源判定、record.status、宿主 source.historical 与图快照，同路径的其它 fork、registry 或项目结果不会串读。

导出使用正式 saveFile，并说明宿主默认副本。导入支持 openFile 或粘贴、显式后端合并，显示真实 imported、skipped、conflicts、warnings。导入按 UTF-8 限制 8 MiB；大 JSON 仅显示前 4000 字符，完整内容仍提交，避免全量文本域阻塞。

## 桥接与文本安全

send 在发送瞬间强制捕获 projectId。select-node、open-source、semantic、expand-dependency、save-note、migrate-note、save-reading、save-view、ai-request 同时捕获 expectedSnapshotId，调用方不能用同名字段覆盖捕获的身份；初次 ready 无项目时例外。expectedRevision 继续约束存储并发，源码快照单独校验。

RequestGate 关联发送时项目、根路径、快照、所选节点与最新刷新请求。旧项目、旧节点、旧快照和较低存储修订不能覆盖当前阅读；旧快照写操作错误准确显示，草稿保留。宿主 focus-current 主动选择会在对应图可用后生效。

双向 transport-chunk 保留原 requestId。序列化消息超过 1 MiB 后按 UTF-8 边界切为最多 256 KiB 的片段，总计不超过 80 片/20 MiB；接收端最多四个并发传输、累计 20 MiB、30 秒过期。允许乱序和等同重复片；冲突重复、跨项目/请求混片、超量、嵌套及无效 JSON 拒绝。重组后仍经过业务身份校验，transferId 不构成授权。

源码、笔记、路径和错误使用 textContent/纯文本节点；AI Markdown 由 Lexer 词法树映射到固定 DOM，原始 HTML 仍是文字，SVG 使用 DOM API。只有脱离页面的 textarea 用于单个已匹配字符实体解码，不解析整段模型文本；没有 eval、远程脚本、localStorage、sessionStorage。桥接、版本、草稿、折叠、分片和来源隔离的关键逻辑有中文注释。

## 实际验证结果

### 本轮 Agent 结果接收与 Responses 设置

- 新增纯函数定向测试：**2 项通过、0 失败、15 个断言**；验证 UTF-8 体积边界、原文保留，以及任务操作只绑定项目而不重建原快照。运行时过滤了上一轮 52 项测试。
- Agent 接收浏览器定向：**17 项通过、0 JavaScript 错误、退出码 0，33.9 秒**。覆盖任务区分、暂停/上下文状态、missing/pending/accepted、按任务隔离草稿、无效结果与保存失败原文保留、1 MiB 预算、旧格式 JSON 手动接收、完成状态刷新恢复、纯文本呈现、原请求绑定和 Responses 配置。
- 视觉检查后修正输入改变时的过期局部错误提示；针对该表单补充 **3 项检查通过、0 JavaScript 错误、退出码 0，14.3 秒**，未重复无关的地图交互全套。
- 截图位于 /tmp/atlas-agent-result-ui/：agent-result-dialog.png、agent-results-accepted.png、responses-api-settings.png。已实际查看并确认弹窗、任务身份与状态、模型地址表单可读且无遮挡。
- 这些检查使用隔离浏览器和内存宿主，没有调用真实模型、触发真实 IDE Agent 或读取用户结果文件。后端协议/结果文件接收验证由主控记录。

### 上一轮完整界面验收基线

- Bun 纯 JS：**52 项通过，0 失败，809 个断言**。除既有图过滤、路径、来源/版本隔离、分片与异步归属外，覆盖手工坐标、过渡空图保留状态、外包来源投影、跨文件函数调用、真实父链导航、循环/局部导航、面板限值和响应式偏好恢复。
- 隔离 Chrome：**121 项通过，0 未捕获 JavaScript 错误，退出码 0，约 41.3 秒**。使用真实鼠标完成节点拖动/点击、细连线命中及两端高亮、左右分隔条调宽；覆盖取消/捕获/键盘操作、保存恢复、宽窄屏转换、hover/focus/disabled、图例与统计不遮挡，保留全部原有笔记/迁移/AI/文件桥回归。本轮增加相同 snapshot 重新读取预览、AI 过期时不重放且保留草稿，以及两种宿主主题下工具栏/设置控件等高的检查。900 像素窗口验证等待 ResizeObserver 完成布局后再读取宽度，避免同步断言早于浏览器布局更新。
- 独立复核后补充同 snapshot 逆序预览响应门控。修正后定向执行仓库中的 3 个恢复交互场景，**4 项检查通过、0 JavaScript 错误、退出码 0，约 16.4 秒**：同内容恢复重新读取、同节点旧历史预览晚到不覆盖、AI 不重放且保留草稿，以及运行错误检查；纯 JS 全套再次通过。该定向运行复用现有浏览器脚本中的夹具与对应场景，不重复无关视觉验证。
- 可选 ATLAS_REAL_GRAPH 只读加载主控生成的真实 Atlas 分析图，验证 tests/analysis_engine.rs 展开后的调用边和两端高亮，并生成实际图截图。它复用隔离内存宿主，不执行项目源码或调用真实 IDE。
- Bun build 的浏览器模块语法/链接检查通过。
- 对 web 和 tests/ui* 执行 git diff --check 通过。

本机命令：

    /Users/zhougm/.bun/bin/bun test tests/ui-core.test.js

    ATLAS_PLAYWRIGHT_MODULE=/Users/zhougm/.agents/skills/gstack/node_modules/playwright/index.mjs \
    ATLAS_BROWSER_EXECUTABLE="/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" \
    ATLAS_UI_SCREENSHOTS=/tmp/atlas-ui-refined \
    ATLAS_REAL_GRAPH=/tmp/atlas-interaction-graph.json \
    /Users/zhougm/.bun/bin/bun tests/ui-browser-smoke.mjs

    /Users/zhougm/.bun/bin/bun build web/atlas.js --target=browser --outfile=/tmp/atlas-ui-validation.js

最终截图位于本机 /tmp/atlas-ui-refined/。视觉精修截图为 refined-workbench-host-blue.png、refined-workbench-dark.png、refined-settings-host-blue.png、refined-settings-dark.png；另保留 navigation-dependencies-light.png、edge-endpoints-light.png、primary-hover-host-blue.png、map-narrow.png、real-atlas-navigation.png、real-atlas-dependencies.png、real-atlas-call-selected.png。已实际查看浅/深工作台、设置表单、窄屏与真实调用选择截图，确认原生按钮装饰已消除、布局无文字遮挡；real-atlas-* 使用主控真实分析图，其余为明确标识的合成夹具。截图和测试夹具均不进入插件包。

## AI 解读 Markdown 预览（12 月 11 日更新）

问题是 renderAnalysis 将 analysis.markdown 直接交给纯文本 element；默认预览现在由独立 atlas-markdown.js 负责，存储字段、源码锚点、请求归属和当前/历史快照判断均不变。旧结果重新加载后直接使用预览，不需要模型重算或数据迁移。

正文支持一至六级标题、强调、删除线、段落、硬换行、引用、有序/无序与嵌套列表、任务框、行内代码、围栏/缩进代码、表格、分隔线及参考式链接。采用本地 Marked 18.1.1 Lexer，使用固定分支创建元素，原始 HTML 按文字显示。字符实体仅解码一次；代码不解码；自动链接保持 URL 字面值，参考式链接定义不泄露到正文。深层或异常格式按单份解读退回完整原文，不中断其它卡片。

排版沿用宿主字体、配色、间距与焦点样式。代码块和表格各自横向滚动，窄侧栏不被撑宽。外部图片只保留说明和链接，不自动加载远程资源。HTTP(S) 链接阻止 iframe 自行导航，用户点击后经带项目绑定的 open-external-link 消息调用公开 host::open_url；宿主不支持的邮件、本地与相对地址保留可读文字。无需增加权限或改变宿主沙箱。

本轮定向验证：ATLAS_UI_ONLY=markdown 隔离 Chrome **17 项全部通过，0 个未捕获 JavaScript 错误，退出码 0**。覆盖 Markdown 结构、实体一次解码、原代码保持、参考链接和自动链接语义、原始 HTML/图片处理、项目绑定外链点击、刷新后正文与来源不变、920 像素窄窗口局部滚动和深色主题。根控制器与测试同事实际查看了预览截图。命令沿用上面的 Playwright 与 Chrome 路径，并增加 ATLAS_UI_ONLY=markdown；截图在 /tmp/atlas-markdown-preview/，不进入插件包。

后端只针对新增外链消息运行 cargo test --locked --test bridge_integration markdown_external_links，**3 项通过，0 失败**，覆盖真实 MockHost opened_urls 记录、无效地址拒绝与缺失/跨项目/无项目拒绝，确认不改变已有成果修订。Bun 浏览器模块构建、严格 Clippy、Rust 格式检查、git diff --check 与 Wasm release 构建通过。本轮没有修改分析引擎和 AI 协议，也没有重复运行这些不受影响的测试。

## 验证边界和真实限制

- 自动化使用隔离 Chrome 与内存宿主，网络仅允许测试页面的 loopback 地址，不宣称真实模型执行或原生 OpenIDEA 全链路验收。WebKit gesture 去重逻辑经事件测试验证；真实 Mac 硬件捏合仍以本机实际使用结果为准。
- 画布最多显示 220 个节点，等价列表一次最多 1000 个；仍可通过搜索/聚焦访问全部匹配节点。证据一次显示前 100 条，源码预览最多 600 行，超限有提示。结构图不声明语义完备。
- 已保存 AI 输出默认使用 Markdown 预览，原始 HTML 保持文字，图片不自动加载；实时流片段仍为临时文本。代码围栏保留原文，未新增公式/图表语言执行器。静态流程不是运行回放。
- 未保存草稿只在当前页面内存中，关闭或重载 frame 后不保证恢复。保存后的数据进入项目 .atlas/；提供未保存提示及尽力而为的关闭提醒，不假称沙箱支持可靠的自动持久化。
- 外部原生跳转、语义查询、文件读取、Cargo、网络和秘密服务以宿主实际授权及实现为准，界面保留准确错误和自有预览边界。

## 文件右键与双向阅读范围（12 月 11 日更新）

项目树与编辑器文件标签使用公开菜单扩展点注册“Atlas：分析此文件”。命令只接收当前项目内单个真实 Rust 文件，取 CommandContext.selected_paths 而不是活动编辑器路径。不存在、目录、符号链接、项目外、非 Rust 及多选输入均明确拒绝。宿主源码未修改，仍使用锁定的 0.1.59 SDK/API 1.22。

命令复用可用索引；无图、失效、缺少文件或所选源码哈希过期时有界刷新。pendingFileFocus 只在桥接会话中保存意图，不改保存视图或存储 revision。带唯一 commandId 的通知和 ready/state 共用同一前端处理；成功应用后确认对应 ID，旧确认不会清掉新命令，重复状态也不把用户后来的选择改回。项目切换、关闭及显式 focus-current 清理不适用的意图。

文件范围由相同包和来源、相同物理路径的真实文件/符号作为种子，保留不同构建目标的实际节点身份。只通过非 contains 的真实关系查找直接上游/下游；包含边用于显示必要父链，不能把同项目的无关节点带进来。折叠的相关端点只投影到实际可见祖先，原端点、证据与候选状态仍保留。默认打开全部连线，避免局部图超过 18 节点后把未选函数的真实关系再次隐藏。

图按上游、当前文件、下游三个区域排列；双向循环节点只显示一次并说明，文件中的函数保持展开。选择邻居只读其源码，起点不变；主动聚焦邻居可继续阅读。上下游按钮围绕文件起点切换，重复点击恢复双向。局部手工坐标与进入前坐标分开，返回恢复原呈现，但不会撤销后续阅读路径、固定节点或侧栏宽度变更；格式化只重排当前地图。

## 显示面积与阅读栏压缩（12 月 11 日更新）

项目条缩到约 44 CSS 像素，项目名和路径同排；导航、搜索和地图路径操作条分别以约 36/40/36 像素起布局。统计与图例空间足够时同排，连线详情只在选中关系时占下一行。底部节点操作和缩放合并为一条工具栏，窄窗口自然换行；画布操作说明留在无障碍标签，不再长期占据一整行。

画布、导航和阅读面板按分隔线铺开，列表与工具条减少重复边距；32 像素控件、正文大小、缩放按钮、侧栏拖宽范围和宿主主题继续保留。适应地图按实际分组及节点的联合边界计算，边缘保留 16 像素；负坐标和分组标题仍纳入视野。

阅读栏标题使用短名称，完整符号名可悬停和展开查看；路径/行号、包版本、短内容指纹以及未保存/历史状态保持可见。“来源与版本”展开后提供完整来源、哈希、快照、Git 与 features；内容过长时局部滚动。重复的“签名与文档”默认收起，让实际源码先进入视野。源码读取、历史快照提示仍放在折叠区外。同一节点重渲染保留用户的展开状态，切换节点恢复紧凑摘要。

### 文件入口与紧凑布局验证

- 文件命令后端定向：4 项通过，覆盖右键目标优先、首次打开、已有图复用、缺失/过期文件刷新、多构建目标、无效输入、命令确认和不改保存视图/revision；原源码预览与未保存快照回归 1 项通过。
- 纯图算法：新增 8 项，连同既有测试共 62 项通过、1094 个断言，验证直接双向范围、循环、折叠边投影、同文件多上下文、过滤与局部布局。
- 文件 UI 定向：19 项全部通过、无未捕获 JavaScript 错误，覆盖首次 ready 与已打开命令、去重确认、三分区、排除无关节点、上下游/折叠/选择、保存恢复、拖动/格式化和返回；该会话结束后被清理，仅保留完整通过输出，不单独声称观察到退出码。
- 紧凑布局：44 项通过、无未捕获 JavaScript 错误、进程退出码 0。三档宽度均无页面横向溢出、控件高 32px、底栏命中且互不覆盖。适应地图包含全部分组/节点，真实拖到负坐标后仍能完整适应。来源与签名文档展开、节点切换、常显错误、Markdown 和局部滚动均通过。
- 源码正文维持 12px、AI Markdown 正文维持 13px；增量来自工具区与重复内容收拢。以下数值是同一合成文件图、同窗口尺寸的隔离 Chrome 对比，实际宿主主题字号可影响最终尺寸。

| 窗口 CSS 尺寸 | 改前画布高度 | 改后画布高度 | 画布增量 | 改前正文区高度 | 改后正文区高度 |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1920 × 1080 | 667.8px | 802.0px | 134.2px | 534.0px | 738.9px |
| 1360 × 900 | 487.8px | 622.0px | 134.2px | 354.0px | 558.9px |
| 920 × 900 | 452.8px | 571.8px | 119.0px | 354.0px | 558.9px |

宽窗口顶部四条区域实测 44/36/40/36px，统计栏 28px、合并底栏 36px；920 宽度下统计栏和底栏因正常换行约为 46.2/68px。正文区为共享的 inspector-content，三档约增加 205px。数据在 /tmp/atlas-layout-before.json 与 /tmp/atlas-compact-layout/layout-measurements.json；截图在 /tmp/atlas-compact-layout/，已直接查看 1920/920 源码以及 1360 深色 Markdown，实际数据来自明确标识的测试夹具，不冒充用户项目。

独立复核发现返回原节点时未同步 activeNoteId 和阅读路径位置，已在 focusBack 按恢复后的项目/节点取回笔记偏好并更新 flowIndex；不更改笔记草稿内容或源码绑定。

对此单独运行 focus-notes 红绿回归：旧静态快照准确复现错误并退出 1；当前修正 8 项通过、无未捕获 JavaScript 错误、退出 0。返回 A 恢复 A 的已有笔记与阅读步骤，再选 B 恢复其未保存标题/正文；两份笔记（含 B 的历史源码绑定）JSON 完全未变，未发送保存或迁移请求。该定向没有重跑 44 项布局或完整 UI 套件。

### 本轮构建与包一致性

- cargo fmt --all -- --check、严格 clippy（--all-targets -- -D warnings）、浏览器模块构建、Wasm release 构建及插件检查均通过。Wasm 编译输出耗时约 1 分 12 秒。
- 安装包 773,206 字节（约 755.1 KiB），共 17 个文件，逐文件与工作区比对一致；测试、夹具、示例、target、node_modules 及项目 .atlas 数据均未打包。
- 安装包 SHA-256：aed02e38fcd30fc27da51778dae8507809a832333c28e1cab1158d2fe4a65833。
- Wasm 2,175,764 字节，SHA-256：320113517feb8aa2b0fe2009f17ca22b0ec8bd37083b039df0d64fd19f4c764b。
- 本机插件链接核对为 treedeep.atlas → /Volumes/T-DATA/RustProjects/openide_plugins/treedeep-atlas。验证使用隔离浏览器和内存宿主；未重启用户 IDE，未调用真实模型或修改 OpenIDEA 宿主源码。

## 文件右键仍显示全图：本地链接升级修复（0.1.1）

用户反馈 runlume 中任意 Rust 文件执行“分析此文件”后仍打开全图。上一轮验证只加载新的前端页面，漏掉了“旧页面已经打开，再更新本地链接”的升级场景。

### 原因与修复范围

已对照本机 OpenIDEA 0.1.59 对应的宿主提交 d63a0b9 核实：

- Linked 插件没有安装包 digest，crates/ide-host/src/plugins/web.rs 的 web_revision 回退到 manifest.version；页面路径包含 treedeep.atlas/v0.1.0/web/index.html。
- WebView.tsx 的 usePageUrl 在新旧 URL 一致时保留原页面。重编译 Wasm 会重新装载后端，但仍使用同一版本号时，已打开的 iframe 不会导航到新的前端代码。
- src-tauri/src/plugin_web.rs 对 JS/CSS 返回 public, max-age=31536000, immutable，相同地址重新导航仍可能复用旧资源。
- commandsChanged 会刷新插件 store。WebView 自己订阅新的 PluginInfo，即使工具窗口贡献组件被复用，也会重新取页面地址；版本改变后 iframe 与所有相对资源地址一起更新。

Atlas 的旧前端只把 select-node 当作选中节点，不识别 file-relations 文件范围。新后端与旧页面混用能够复现本次现象。本次同步将 plugin.toml、Cargo.toml 及锁文件中 Atlas 自身的版本升为 0.1.1，更新安装包名称、版本说明及本地链接交付说明。插件 ID 与入口保持一致，分析逻辑、保存视图及笔记来源绑定没有改动。Manifest 中增加了版本与页面缓存关系的中文注释。

### 有缓存升级的红绿回归

使用真实旧提交 662b694 的网页资产和当前网页资产，在隔离 Chrome 中按宿主版本路径、消息契约与 immutable 缓存头进行实验，没有通过 page.route 拦截请求（该方式会禁用浏览器缓存）。

| 场景 | 观察结果 |
| --- | --- |
| 旧 v0.1.0 页面保留原 URL，新后端发送文件命令 | 红灯复现：只选中 center.rs，9 个全局节点仍含项目根与无关文件，没有聚焦确认 |
| 服务端替换为新资产，重新导航同一 v0.1.0 URL | 红灯复现：atlas.js 请求次数仍为 1，CDP 标记 disk-cache，继续显示全图 |
| 新 v0.1.1 URL，首次 ready 带 pendingFileFocus | 绿灯：中心文件、2 个内部函数、上下游文件与外包共 6 个节点，正确确认命令 |
| v0.1.1 页面已打开，再收到另一文件的 select-node → state | 绿灯：起点切换到 caller.rs，仅保留 3 个相关节点，正确确认新命令 |

四阶段均符合预期，进程退出码 0，无未捕获 JavaScript 错误。已直接查看红绿截图。旧 atlas.js SHA-256 为 d1d3fae46f56ae9e6cf12b2db1a8518960d70e860b1947f6acb2af35229d9d32，当前为 075e9e561252f2ef40d6530db0081e8cb966eb4c87ba529c036a4aad7268c357。完整实验、网络证据与截图位于本机 /tmp/atlas-web-cache-repro/，未打入安装包。

这是隔离浏览器中的升级复现与宿主源码核验；没有直接操纵用户正在运行的 OpenIDEA 页面，不将模拟宿主验证表述为原生 IDE 全链路验收。用户无需删除 .atlas 数据或重新创建笔记。

### 交付核验

- Wasm release 构建、0.1.1 插件包检查与 git diff --check 通过；本轮只有版本与文档变更，没有重复执行无关分析/AI测试。
- dist/treedeep.atlas-0.1.1.oiplugin 为 773,741 字节（约 755.6 KiB），17 个文件均与工作区逐字节一致，测试、夹具、示例、构建目录及 .atlas 数据均未打包。
- 安装包 SHA-256：98b09a0b4ca6e47e05044be130ec2bfb4aa65b0a8338a35a019986e8c393709e。
- Wasm 为 2,175,778 字节，SHA-256：cf65696dedc07a6e953e0f2cb330971c09d3322fee4d57c0e8c4b4a12b98b5a8。
- 本机链接仍为 treedeep.atlas → /Volumes/T-DATA/RustProjects/openide_plugins/treedeep-atlas，新版本页面路径为 treedeep.atlas/v0.1.1/web/index.html。
