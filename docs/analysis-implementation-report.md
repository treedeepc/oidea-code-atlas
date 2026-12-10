# Rust 分析引擎实现记录

## 已完成范围

实现位于 src/analysis/{mod,cargo,rust,source}.rs；回归测试位于 tests/analysis_engine.rs。未修改 OpenIDEA 源码、公共 model/Cargo 配置或其他实现者文件；未提交或推送。

公开接口：

- analysis::analyze(&ProjectInput) -> Result<Graph, String>。
- analysis::analyze_external(&ProjectInput, &PackageIdentity) -> Result<Graph, String>。

两者只消费已授权的输入文本，不读磁盘、不执行 Cargo、不自动扩大外部包访问范围。外部入口保留传入包的权威身份，源码锚点改为包根下绝对路径，节点标 external，返回的图碎片由桥层合并；主图项目与快照不应被碎片替换。

## 结构与关系

使用 syn 解析 Rust，覆盖工作区/包、Cargo target、文件、内联与文件模块、函数、方法、struct/enum/union、trait、impl、类型别名、常量及宏声明。保留文档、声明签名、可见性、入口和 cfg 条件；支持常规 Cargo target 自动发现、显式 target 路径、普通模块路径、直接 path 属性和嵌套函数。

Cargo metadata 可用时原样保留 package id/source/manifest_path，并记录解析 features、normal/dev/build、target 与声明的可选性、默认 features、重命名等。Cargo.lock 的 checksum 按来源、名称、版本联合匹配。没有 metadata 时，清单声明、lock 身份与本地源码身份分开，明确标注 declared/partial；不根据同名同版本就猜测解析关系。

contains 与 metadata resolve 边可标 confirmed。调用、类型使用、use 引用和 trait 实现均为 candidate；同名 cfg 分支保留多个候选。名称解析使用当前 target/模块路径、明确导入别名及已声明本地依赖，不进行全局短名猜测。参数/局部绑定遮蔽、未知接收者、动态调用、泛型派发和未解析 trait 分别统计 unknown 覆盖缺口。宏内 token 不会制造调用边。

## 源码锚点

content_hash 是完整输入文件文本的 SHA-256，包含未保存内容；绝不是包 version 或 excerpt 哈希。snapshot_id 由排序后的输入指纹、配置、metadata、提交与未保存状态生成。排除目录内容不参与快照。

SourceRange 使用从 0 开始的 UTF-16 行列，end 为排他边界；范围保留完整声明/表达式。实现按 proc-macro2 的字节范围切片，补回 syn 剥离的 BOM/脚本首行偏移，再转 UTF-16，覆盖中文、emoji、CRLF。行起点预索引避免大文件定位重复扫描全文。

SourceAnchor.symbol 使用完整限定名，并区分 trait/inherent impl、不同模块及 cfg 定义，避免同文件同名符号的笔记串线。analysis_config 是配置内容的稳定指纹，不含项目绝对根或图快照；完整配置仍在 Graph.config 中。

## 覆盖和资源预算

固定排除 .atlas、.git、target、node_modules，配置排除项额外生效。相对路径必须归一化后仍在输入项目内，冲突的重复路径直接拒绝。files_discovered 统计符合扫描范围的已提供文件；files_analyzed 统计成功解析的 Cargo TOML/lock 与 Rust 文件，不代表编译器语义覆盖率。

| 边界 | 行为 |
| --- | --- |
| 文件数量/单文件/节点 | 使用 AnalysisConfig 上限，记录实际截断 |
| 输入文本总量 | 16 MiB，超限文件不进入分析 |
| metadata / 配置文本 | 8 MiB / 64 KiB |
| 源码预览 | 最多 2048 字节，按 UTF-8 边界截取 |
| 签名 / 文档 | 最多 2048 / 4096 字节 |
| 节点/关系构建预算 | 2.5 MiB / 1 MiB |
| 等待解析关系 | 约 4 MiB 预算，并限制总数 |
| 关系数量 | 最多 max_nodes × 16，且不超过 250000 |
| 最终图 | 紧凑 JSON ≤ 4 MiB，格式化 JSON ≤ 8 MiB |
| 模块递归 | 最多 128 层，并检测文件模块循环 |

超限不会截短来源身份、哈希或完整范围。最终序列化超预算时先裁候选关系，再裁叶子结构，同时移除相关边，避免悬空引用。源码预览截取在 coverage.limitations 中说明；图结构/关系/文件被省略时 coverage.truncated=true。语法错误保留文件节点、原始版本锚点与其他成功结构；模块缺失和归属不明文件明确展示缺口。

## 已执行验证

2026-12-10 UTC，在实际项目目录、feat/atlas-v1 上执行：

- cargo check --lib：分析模块首次编译通过。
- rustfmt --edition 2024 src/analysis/mod.rs tests/analysis_engine.rs：完成，mod.rs 的子模块一并格式化。
- cargo test --locked --test analysis_engine：最终 16 passed、0 failed；本轮测试运行 5.43 秒。
- cargo clippy --locked --test analysis_engine -- -D warnings：分析模块相关诊断已修复。最后一次整库运行仍被并行桥/笔记模块的 collapsible_if 阻断；对应实现者已收到具体位置，最终全量 clippy 由主控执行，本记录不声称它已经通过。

16 项测试覆盖多 crate 和继承配置、声明依赖的 features、metadata 权威来源和依赖类型、同名同版本不同来源、外部包身份、Unicode/BOM/脚本首行/CRLF 精确定位、cfg 与宏、动态/遮蔽/泛型调用、别名与嵌套函数、文件/字节/节点上限、语法错误保留、确定性快照、路径边界、显式模块路径、限定符号身份以及图/预览大小预算。

首次测试发现并修复了根目录相对路径拼接以及 TOML 0.9 文档解析入口问题。大文件回归还促成按行索引定位及逐文件消费 AST，避免缓存并复制整个项目的语法树。

## 已知边界及桥层要求

- cfg/cfg_attr、目标条件与 features 的实际激活不在语法引擎内求值；不代表当前编译目标完整可达图。
- 不展开宏，不运行 build.rs，不推导生成文件；glob/re-export 的完整解析、receiver 类型、动态派发、复杂关联类型、外部函数和 FFI 仍可能 unknown。
- 预览可能不足以包含整个函数，完整源码预览必须由桥按已验证路径读取，且校验完整文件哈希。
- proc-macro2 的 span-locations 使用线程局部 SourceMap 保留解析原文。公开纯入口不会擅自清空调用者持有的 Span。桥层须在 analyze/analyze_external 返回普通 Graph/错误、所有 AST 已释放后调用公开 invalidate_current_thread_spans；桥内其他 syn 解析也须遵守相同生命周期。已与主控、桥实现者协调。
- 本模块测试未替代宿主内真实 UI、全量 WASM 构建、打包或实际项目只读分析验收，这些由整合流程执行。

## 独立复核存储与笔记

只读复核 src/notes.rs 与 src/store.rs，未改这些文件。发现并反馈：

1. 原 load 只限制单文件，全部记录反序列化后才检查总体大小；已复读确认主控改为共享 consumed 预算，在每条记录反序列化前检查。
2. 原 validate_anchor 未要求包名、来源和分析配置存在；已复读确认主控补齐非空校验。
3. 清单缺失保护新增在 load 后，save 的 previous=None、revision=0 路径仍需同样保护或显式恢复协议；复读时已反馈主控继续处理。

固定 bucket + 内容哈希记录路径、冲突导入副本与幂等处理、失败清单提交保留既有记录这些路径，未发现新的覆盖或来源串线问题。最终存储回归结果以主控记录为准。


## 2026-12-11 依赖来源与函数调用修复

本轮针对“外部依赖都从项目根出发”与“展开文件后看不到函数调用”的实际图反馈作如下修正：

- 外部 package 不再设置项目根为 parent，因而不会再生成错误的 project → external confirmed contains。外包仍是图节点，并保留真实声明、锁文件及源码使用关系；外包内部结构归属不受这项规则影响。
- 无 Cargo metadata 时读取每个 Cargo.lock 条目自身的 dependencies，建立包 → 包的 locks-dependency。边保持 candidate，条件包含 resolution=lockfile、activation=unknown；这只表示锁文件记录，不代表当前平台和 features 的激活结果。
- 同一个工作区锁文件中，无 source 的自身/成员包条目只有在名称、版本与工作区归属能唯一对应时才复用本地 package，避免再生成一个“外部自身包”。依赖 selector 按名称、可选精确版本及可选完整 source 筛选；候选不唯一就记录 lock-dependency-unresolved，不猜测来源。
- 声明依赖仅能关联到其 owner 自身锁记录中的唯一兼容包条目。关联依然为 candidate，带 declaration-match=unique-owner-lock-entry；复杂版本范围或多来源歧义保留未解析声明节点。没有自行补一套 Cargo semver/feature 求解器。
- 外包未展开时，明确依赖别名对应的 calls、uses-type、references 可以落到外部包边界，from 仍为真正的函数、类型、模块或文件。条件标注 target-scope=external-package、symbol-resolution=unverified，证据说明具体符号和运行时派发尚未验证；不将包边界称为已解析外部函数。
- 支持清单重命名、模块级 use 别名和 extern crate 引用。局部变量/参数遮蔽、同名本地模块以及指向本地模块的显式导入不会被改画为外包调用。仅出现在锁文件中的传递依赖不会自动进入源码可引用的依赖命名空间。

### 关系预算修正

实测旧缓存中 tests/analysis_engine.rs 已有结构节点，却没有任何非 contains 关系；pending-relation-byte-limit 和图预算均已触发，导致后处理的文件被前面的长源码片段挤出。

本轮将关系 SourceAnchor 的预览压至 256 字节，节点预览仍最多 2048 字节。原始 range、完整文件 content_hash、snapshot、package 和版本字段保留。待解析关系沿用总约 4 MiB 上限，但按输入 Rust 文件分配配额。文件内 calls / implements / uses-type / references 各保留 60% / 10% / 15% / 15% 的字节份额，暂未使用的份额可借用，后续类别出现时可以收回；同类别中让尚缺证据的来源节点替换占有较多配额的节点。输出阶段按 calls 每轮 3 条、其它类别每轮各 1 条加权轮转，每类内部再按文件、来源节点轮转，不再依次耗尽第一个类别/文件/函数的全部关系。

节点 2.5 MiB、关系 1 MiB、最终紧凑/格式化 JSON 4/8 MiB 的上限未提高。配额导致的丢弃和替换继续统计 pending-relation-byte-limit，并明确 coverage.truncated；关系缺失仍表示 unknown。该策略保护后续文件的基本可读性，不承诺在有界图中保留每一次调用。

### 本轮验证

- cargo test --locked --test analysis_engine：最后一轮 22 passed、0 failed，测试耗时 4.97 秒；其中原 16 项回归全部保持通过。
- 新增回归分别覆盖真实 caller → 外包和 direct → middle → cfg-if 锁链、本地自身包不重复、锁文件多来源精确 selector 与歧义、同文件/跨模块函数与导入重命名调用。
- 预算回归在首文件放入 2400 个带较长中文参数的调用，同文件末尾另放调用者，并再放 8 个后续模块文件；逐一断言末尾/后续调用者仍有 calls，截断标记为真，图保持 4/8 MiB 上限，边预览 UTF-8 安全且全文哈希不变。
- 另以同一文件 1800 个调用实际触发最终关系预算，再放置 trait 实现、类型使用和 use 引用，验证加权轮转后四类关系均保留。此回归防止 calls 优先策略退化为独占全部图预算。
- Git URL 与 branch/tag/rev 的非空选择器集合必须与锁文件完全匹配，不能把变更来源的新声明绑定到旧锁包。自定义 registry 名称缺少 URL 映射时保留声明身份；对应正反例已回归。
- 第一轮 20 项之后的 analysis clippy 已通过；后续类别/来源小修的最终 all-targets clippy 与全量构建统一交主控执行。
- 本项目真实图 smoke、全量测试、WASM 和界面联调由主控统一执行，避免在并行工作区重复改动构建与缓存。

函数体内 use 的完整词法作用域、glob/re-export 链、复杂方法接收者与动态派发仍保守标 unknown。与本轮新增源码调用边相比，锁文件边是独立证据层；前端折叠展示可投影到可见祖先，但应保留原始 from/to 和证据，不补造项目根调用。
