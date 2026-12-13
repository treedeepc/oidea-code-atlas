# Atlas 0.1.32：Java / Kotlin / Groovy 验证记录

日期：2026-12-14（Asia/Shanghai）

## 基线与开发位置

- 基线：最新本地 Atlas 0.1.31，提交 `6a2dedd5d1fa3e1502f26803f3a10be312831c50`，包含自适应批次、关系分片和 OpenIDEA 0.1.60 原生窗口支持。
- 开发分支：`feat/atlas-java-analysis-20261214`。任务随后扩展到 Kotlin、Groovy，三种语言在同一分支交付。
- 独立工作树：`C:\Users\zhougm\Work\OideaProject\plugins-worktrees\treedeep-atlas-java`。
- 插件版本：Cargo.toml、Cargo.lock、plugin.toml 同步为 0.1.32。
- SDK / CLI：0.1.60；SDK 锁定 `f18c9e99`，构建组件公开 API 1.23。

## 已实现范围

| 范围 | 行为 |
|---|---|
| Java | 普通、模块及紧凑编译单元；类、接口、枚举、record、注解、嵌套类型、字段、方法、构造器及来源 |
| Kotlin | .kt / 普通 .kts；类、接口、object / companion、属性、函数、构造器、typealias、顶层及扩展函数 |
| Groovy | .groovy / .gvy / .gy / .gsh、普通 .gradle、Jenkinsfile；CST 声明、脚本函数与保守引用 |
| Maven / Gradle | 共享模块身份、静态名称与版本、直接依赖、清单来源；build/settings 文件不重复作为源码 |
| 混合关系 | Java / Kotlin / Groovy 六向已知类型调用、导入、继承、实现和类型引用；全限定名与参数数量唯一时输出候选 |
| 原有流程 | 目录发现、原生右键、未保存源码、按需阅读、AI 原文证据、分批归档、续分析、关系分片、来源校验 |
| UI | 语言筛选、类型图标和颜色、构造器阅读路线、JVM 文件菜单；沿用原有阅读与 AI 交互 |
| 兼容策略 | 缓存版本 6 与 JVM v3 语义；旧断点不混写新结果，原笔记与历史数据保留 |

解析器固定为 java-lang 0.6.0、ktrs-parser / lexer / syntax 0.5.1、tree-sitter 0.27.2、dekobon-tree-sitter-groovy 0.7.0；XML 使用 roxmltree 0.21.3。版本已在开发时通过官方发布信息核验，并写入 Cargo.lock。

不需要 JDK、Kotlin 或 Groovy 运行时；不执行 Maven / Gradle、项目脚本或注解处理器。Groovy 语法库包含 C 代码，插件开发环境的 Wasm 构建使用 WASI SDK 35，Windows 原生测试使用 MSVC；使用者无需安装这些开发工具。

## 审查中修复的问题

- 语言声明提取完毕后统一解析 JVM 待决关系；索引排除非 JVM 声明，避免同名 TypeScript 类型干扰。
- 重载歧义、局部变量 / 泛型遮蔽、显式 this 与字段所有者、静态和实例接收者分别处理；字段或属性不会误连同名方法。
- Java / Groovy 不推测 Kotlin 顶层函数的生成 facade，也不把 Kotlin 默认参数当作自动生成的 Java 重载。
- Kotlin 扩展函数按声明与调用两侧的类型身份核对；局部函数不注册成全局函数。
- Kotlin 对跨语言父类型的 extends / implements 归一化与关系分片保持一致，分页并集不会遗漏继承关系。
- AI 目录取样把 JVM 源码和完整必要清单共同准入；必需清单超量、过大或实际读取失败时跳过对应源码并说明原因，不借用祖先或无清单身份。
- 默认排除 .gradle 和 build 产物；依赖邻居、解析深度、token、待决关系数量和实际字符串字节均有边界。

## 验证

### 自动验证结果

| 验证 | 最终结果 | 证据 |
|---|---|---|
| Rust 全量回归与失败项复验 | 584 项通过，2 项既有手动诊断忽略，无未解决失败 | `dist/jvm-native-final.log` + `dist/jvm-pause-final.log` |
| 新增 JVM 集成测试 | 95 项全部通过 | Java 21、Kotlin 20、Groovy 13、共享 JVM 13、构建清单 8、桥接 13、AI 上下文 2、错误归档 5 |
| 严格 Clippy | `--all-targets -- -D warnings` 通过 | `dist/jvm-clippy-final.log` |
| 格式与补丁检查 | `cargo fmt --all -- --check`、harness rustfmt、`git diff --check` 通过 | 最终代码检查 |
| 前端完整测试 | `bun test tests` 退出码 0 | 本轮前端改动完成后执行 |
| Wasm 工具测试 | Python unittest 15 项通过 | WSL Debian；`tools/wasm-fuel/test_runner.py` |
| 最终 Wasm 构建 | `wasm32-wasip2` release 通过 | `dist/jvm-wasm-final.log` |
| OpenIDEA 组件校验 | 0.1.32，8.3 MiB，plugin API 1.23，通过 | `dist/jvm-plugin-check-final.log` |
| 实际组件混合项目 | 42 / 42 源码完成并归档，未读 0，解析错误 0 | `dist/fuel-repro/jvm-smoke-IWCa4e/evidence.json` |

Rust 计数说明：最终全量运行得到 582 通过、2 失败、2 忽略；仅剩 `analysis_pause_recovery` 的两个测试使用了异步文件发现之前的回执总数。将夹具调整为读取首批已提交断点的总数后，单独复验该目标得到 2 / 2 通过，随后严格 Clippy 通过。此后没有改动生产代码；没有把这两次命令表述为一次全量成功运行。

两个忽略项均为既有的手动入口：真实用户项目扫描需要 `ATLAS_REAL_PROJECT / ATLAS_REAL_TARGETS`，已知版本成本诊断需要 `ATLAS_FUEL_DIAGNOSTIC_TARGETS`。本轮没有将失败用例改成忽略。

### 既有回归与修复依据

最初完整运行出现 8 项旧测试失败，新增 JVM 集成全部通过。已在独立临时工作树的原始基线 `6a2dedd` 上原样复现同样的 8 项失败，证据为 `dist/jvm-baseline-regressions.log`。基线核验工作树在使用后已移除。

- 5 项批次及断点测试仍写死旧的 16 / 32 文件批次，现改为读取公开的动态批次、已提交断点与累计进度；保留快照、用量、恢复原因、结构化证据和存储字节不变的断言。
- 2 项 SDK Mock 测试改为匹配 0.1.60 对已展开凭据请求的 handler 错误脱敏行为，仍验证只发出一次请求、终态不可重放、不能标成未发送权限错误、凭据不出现在结果中。此处仅描述 Mock，不将真实宿主的重定向分类等同于 Mock。
- 1 项预算测试揭示既有生产缺陷：`contains` 结构边在每个关系页均保留，已占满 `maxEdges` 时继续分片无法释放空间。现阻止这种无效分片，沿用预算停止及证据保存路径；结构仍有余量的语义关系继续分片。新增 2 项 unit，原预算集成测试断言未放宽。

### 最终 Wasm 运行证据

使用 Wasmtime 51.0.1 harness 执行实际插件组件，从 ready、全项目任务到后台 timer 完整推进。隔离夹具含 Java、Kotlin、Groovy 各 14 个源码文件和 1 个 Maven 清单，共 43 个输入、42 个源码目标。

- 任务：`completed = attempted = retainedFiles = total = 42`，`unread = 0`。
- 归档：5 个分片，`hasErrors = false`，`errorCount = 0`。
- 峰值段 fuel：277,054,494；峰值线性内存：7,929,856 字节（约 7.56 MiB）；共 8 次组件调用。
- 宿主正常调用 fuel、后台 fuel 和 256 MiB 内存限制均保持原值。该测量只代表此夹具，不作为大型真实项目的性能承诺。
- 最终 Wasm SHA-256：`ecbf6cdbeea52450838d66ea318c76e526d4a1e9c6c41e2278b80c8344256001`。
- Harness SHA-256：`20806e77bf71d5b76a891b007e94bb4a88fe5d8aa95168b2332ae72fffa044e9`。
- 源文件清单、消息、运行日志与证据：`dist/fuel-repro/jvm-smoke-IWCa4e/`。

## 解析与运行边界

这是源码语法分析与候选关系图，不是 Java / Kotlin / Groovy 编译器或完整 classpath 类型检查器。动态 Groovy receiver、metaClass / methodMissing、闭包委托、反射、Lombok / KSP / KAPT 生成代码、工厂返回类型及完整运行时分派仍未知；未提供的第三方库源码不虚构内部符号。

Java 源码 Unicode 转义的预处理尚未支持，遇到该语法会保留明确解析诊断。深度或其他解析准入边界也会产生诊断，不把未完成的符号解析当作完整覆盖。

全项目任务的 `completed` 沿用既有“已扫描并提交归档的目标数”语义：解析错误保存到归档的 `hasErrors / errorCount / errors` 后继续后续目标；它不等同于符号解析成功数。目录范围任务仍拒绝提交解析失败的批次。测试分别覆盖这两种契约。

已完成的自动验证不替代真实 IDE 中的人工菜单、画布和三种语言项目操作验收。按用户要求，完成后不打包，不生成 .oiplugin；Wasm 组件仅作为运行兼容性验证制品。本次交付开发分支、代码本地提交与验证结果，没有自动安装、推送、合并 main 或发布插件。

## 复现入口

- 原生与前端：`cargo test --locked`、`cargo clippy --locked --all-targets -- -D warnings`、`bun test tests`。
- 开发工具链配置与 Wasm 构建：README 的“开发与验证”。
- 实际 Wasm 混合项目：`tools/wasm-fuel/jvm-smoke.mjs`，详见该目录 README。
- Java 阅读示例：`examples/java-demo`。
