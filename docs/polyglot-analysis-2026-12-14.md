# 多语言分析支持与限制

更新日期：2026-12-14。

全局模型设置、首次默认值、普通 AI 慢连接及多语言提示词的后续修复和最终组件验证见 [全局模型设置与 AI 解读收尾验证](model-settings-verification-2026-12-14.md)。本文保留语言支持整合阶段的构建与测试记录。

Atlas 新增 Python、Go、PHP、C#、C、C++、Objective-C、Dart、Swift、Elixir、Haskell、Scala、Ruby、Odin、Zig 的静态分析入口，保留原有 Rust、Java、Kotlin、Groovy、前端与样式分析。所有声明和关系都来自实际读取的文件；语法关系标记为候选，可以从源码位置复核。

## 如何进入

在项目树、文件标签页或受支持的编辑器正文右键，选择 **Atlas：分析当前**。源码入口分析该文件，目录和项目清单入口分析相应范围。默认打开 Atlas 只列目录，不执行整个项目的扫描。按需读取、目录分批、全项目手动扫描、源码证据、导出和 AI 上下文共用同一套语言识别。

`.C` 和 `.H` 归入 C++；小写 `.h` 先使用 C 语法，必要时回退到 C++。只有语法树确认存在 Objective-C class / interface / protocol 等声明时，`.h` 才交给 Objective-C 分析器；注释或字符串中的 `@interface` 不会改变语言选择。

| 语言 | 源码入口 | 范围分析的项目清单 |
| --- | --- | --- |
| Python | `.py .pyi .pyw` | `pyproject.toml`、`setup.cfg`、`requirements.txt`、`Pipfile` |
| Go | `.go` | `go.mod` |
| PHP | `.php .phtml .php3 .php4 .php5 .php7 .php8` | `composer.json` |
| C# | `.cs .csx` | `*.csproj` |
| C / C++ | `.c .h .C .cc .cpp .cxx .c++ .cp .hh .hpp .hxx .h++ .H .ipp .inl .tpp` | `CMakeLists.txt`、`meson.build`、`Makefile`、`makefile`、`vcpkg.json`、`conanfile.txt`、`*.vcxproj` |
| Objective-C / Objective-C++ 子集 | `.m .mm` 以及确认有 Objective-C 声明的 `.h` | 原生清单、`Podfile`、`*.podspec`、`project.pbxproj` |
| Dart | `.dart` | `pubspec.yaml` |
| Swift | `.swift` | `Package.swift` |
| Elixir | `.ex .exs` | `mix.exs` |
| Haskell | `.hs .lhs` | `*.cabal`、`cabal.project`、`stack.yaml` |
| Scala | `.scala .sc` | `build.sbt` |
| Ruby | `.rb .rake .gemspec`、`Rakefile` | `Gemfile` |
| Odin | `.odin` | `ols.json` |
| Zig | `.zig` | `build.zig`、`build.zig.zon` |

`Package.swift`、`mix.exs` 和 `build.zig` 优先作为构建清单，不同时作为普通源码分析。其他同后缀文件仍按源码处理。清单只提供已声明的包身份和有限的直接依赖线索；Atlas 不执行 SwiftPM、Mix、sbt、Ruby DSL、Zig 构建脚本、MSBuild、CMake、Make 或包管理器。锁文件、项目属性、编译命令等可作为已提供的静态上下文，但不代表当前平台的完整构建图。没有清单的源码目录也可分析。

## 各语言的静态边界

### Python 与 Go

Python 提取类、函数、异步函数、方法、类型别名、继承和注解类型，并识别静态 import、相对导入、别名和简单 re-export。调用仅连接明确的本地声明、可解析导入或已知类型的接收者。PEP 695 类型参数会遮蔽同名外部类型。动态导入、monkey patch、未知接收者、星号导入或歧义名字不猜测。

Go 提取 package、函数、receiver 方法、struct、interface、类型别名、字段和变量 / 常量；根据 `go.mod` 与已提供文件处理包导入、别名、包声明名称和同包关系。显式注解、`new` 和复合字面量可提供 receiver 类型线索。重复定义和 build tag 的候选保持保守，跨包私有声明不连接；接口动态分派、反射和编译器推导不作为确认的调用。

### PHP 与 C#

PHP 使用完整 PHP 语法树处理 namespace、分组 `use`、类型和函数别名、class / interface / trait / enum、函数、方法、构造器与属性。可连接明确的类型、`new`、`self`、`parent`、静态成员以及已知类型属性接收者；字面 `include` / `require` 和 `__DIR__` 拼接仅指向已提供的路径。变量函数、变量类、magic 方法、动态属性、反射、autoload 执行、trait adaptation 和运行时条件定义不求值。

C# 处理块级或文件级 namespace、class / struct / interface / record / enum / delegate、方法、构造器、主构造器、record 属性、字段和局部函数，支持 `using`、别名、`using static`、`global using` 和已提供的 partial 声明。参数数量、默认参数和 params 提供有限筛选；同元数而需编译器类型推导的重载不选择。未知或 dynamic receiver、delegate 调用、扩展方法绑定、反射、生成代码与预处理配置不推断。

### C、C++ 与 Objective-C

C / C++ 提取函数和原型、struct / union / enum / typedef、字段，以及 C++ namespace / class / template 声明、方法、构造器、继承和显式类型引用。头文件声明与限定名定义可以在已提供范围内关联；file-local 声明保持文件隔离。字面 include、直接函数调用、`this` 和已知显式类型的 receiver 可以形成候选。参数数量、默认值和 variadic 仅用于排除不匹配候选。

宏展开、条件编译求值、模板实例化、函数指针、外部 include 搜索、未知 receiver 和同元数类型重载不执行或猜测。静态图不替代编译器的实际 translation unit。

Objective-C 提取类、protocol、category、方法 selector、属性和 C 函数，区分实例方法与类方法。字面 `#import` / `#include`、继承、protocol 实现和明确类型引用可形成关系；消息发送只在 `self`、`super`、明确类型或类 receiver 能对应唯一声明 / 实现时连接。重复 category 实现、`id`、仅 protocol 限定的 receiver、运行时分派、反射和跨语言 ABI 不猜测。

`.mm` 使用 Objective-C / C 语法子集。含不受支持的 C++ namespace、template 等语法时明确报告 `objc-parse` 错误和覆盖截断，并显示 `objcxx-subset` 限制；不能把这项支持理解为完整 Objective-C++ 编译语义。

### Dart、Swift 与 Scala

Dart 提取 class、mixin、enum、函数、方法、默认 / 命名构造器、字段和类型别名。普通库按文件隔离，静态相对 import 与已确认当前包的 `package:` 导入支持别名；跨库私有名字不会误连。明确类型、构造表达式、继承、mixin 与 implements 可形成候选。未知 dynamic receiver、条件 import、show / hide 组合规则、extension 派发、cascade、隐式泛型推导和生成 part 的运行机制不求值；part 的字面路径可显示文件关系，但不据此合并库语义。

Swift 提取 class、struct、enum、protocol、函数、方法、init、属性和类型别名。常规 SwiftPM 布局以 `Sources/<target>/` 为静态模块边界，平铺源码按同一提供范围处理；import 连接提供的模块文件。显式注解、无歧义构造表达式、继承和 protocol 实现可提供候选。名称与元数不足以唯一选择的重载不绑定；参数标签 / 类型推导、尾随闭包匹配、protocol extension 派发、宏和条件编译保持未解析。extension 声明可阅读，其成员不自动注入原类型的调用解析。

Scala 提取 package、class、trait、object、enum、函数、方法、主构造器、属性和类型别名，支持静态 import、namespace 通配和类型别名导入。对象方法、明确类型 receiver、显式 `new` 与继承可形成候选。伴生定义或同元数重载有歧义时不选择；curried 参数推导、implicit / given 转换、extension 派发、宏与 sbt 执行不解析。

这些语言的接收者推断不会因为存在同名类型就把未知函数结果当作该类型实例。同名函数与构造候选冲突时保留不确定性。

### Elixir、Haskell 与 Ruby

Elixir 提取 module / protocol / impl、def / defp、默认参数、多个 clause、macro 声明、struct 和 type；alias、import、require、use 提供导入线索。显式 remote、本地调用和 pipeline 可以按参数数量筛选候选，remote / imported 私有函数不连接。macro、quote / unquote 不展开；匿名函数、动态分派、复杂 import only / except 规则和无括号裸 identifier 的零参调用不猜测。

Haskell 提取 module、qualified / as / list / hiding import、exports、函数 / 多方程 / 签名、data / newtype / type / class / instance / constructor，以及直接命名的函数应用和类型关系。`.lhs` 支持 Bird 与 LaTeX 文字式源码，保留原始字节位置和 Unicode 行列锚点。高阶参数、typeclass 运行时选择、Template Haskell 与 CPP 不执行。

Ruby 提取 class / module、reopen、方法、singleton 方法和 initialize，以及继承、include / extend 类型关系。跨文件关系遵循字面 require / require_relative 和已提供范围；明确的 `Foo.new`、静态调用和 self 可形成候选。send、eval、define_method、monkey patch 和未知 receiver 不推断。

### Odin 与 Zig

Odin 提取 package / procedure、struct / union / enum、字段、常量和显式类型引用。相同目录且相同 package 的提供文件以及字面相对目录 import 可以形成关系；局部变量和参数遮蔽会阻止误连。overload procedure 组、`core:` / `vendor:` 等未提供 collection、polymorphic 求值、函数值和未知 selector 不猜测。

Zig 提取 fn、struct / union / enum / opaque / error 容器、字段、方法、常量及显式类型引用；支持字面 `@import("file.zig")`，保留 public 可见性边界。明确类型 receiver、self 参数方法和参数数量可以筛选调用候选。comptime / anytype 推导、动态或条件导入、usingnamespace 注入、extern ABI 不执行。

## 覆盖、位置与资源预算

Tree-sitter 的 ERROR 或 missing 节点都会导致该文件显式记录语法错误；文件节点仍可保留供阅读，但不会算作完整分析。解析节点数量、深度、解析工作与待解析关系队列有界；节点、边以及字节预算用尽时记录截断原因，不以成功数量掩盖缺口。

源码锚点按实际字节范围转换成编辑器使用的 UTF-16 行列，中文和非 BMP 字符不会靠字节数冒充列数。符号 ID 绑定语言、包、文件、限定名和签名；同一输入在按需、整图与批次模式中保持身份稳定。

批次上下文文件只提供声明和解析索引，不生成其中函数内部的调用边。关系分区在入队与最终落边时遵循同一稳定分区规则；分类需要解析后才能确定的继承 / 实现边在最终关系类型确定后分区。未知 receiver、歧义重载或尚未提供的文件通常表现为缺少一条关系，不能反推出运行时没有该调用。

## 全局模型配置与保存反馈

模型后端、API 地址和模型名称保存到宿主全局存储；API 密钥由宿主安全存储管理，留空会保留已有密钥。模型保存使用独立的 `get-ai-config` / `save-ai-config` 协议，不依赖项目存在、项目可写性、项目修订号或分析预算是否合法。项目范围和分析预算通过单独的「保存分析设置」提交。

「保存模型配置」显示保存中、成功或具体失败原因；成功后弹窗保留可见的全局生效提示和「已保存」按钮。公开配置已保存而密钥保存失败时明确报告部分成功，保留待重试密钥，不伪造整体成功。迟到回执不会清空提交后新增的草稿。

重新打开设置、返回窗口、切换项目和发起 AI 操作时会重新读取全局模型状态。保存后 AI 入口使用该生效状态；尚未保存的模型草稿不会替换当前后端。无项目仍可保存模型；项目预算按钮在无项目时不可用。窗口切换会保护未保存的模型和项目预算草稿。

## 插件推荐范围与宿主版本

源码支持、右键入口和市场推荐是三个不同的入口。插件清单 `plugin.toml` 没有 `suggest` 或 `recommendations` 顶级字段；`marketplace/treedeep.atlas.toml` 的 `suggest` 列表是本地推荐候选，正式市场推荐取自官方 registry 已接受的条目。`activation = ["on-view:atlas"]` 仍表示按需激活。

本地候选列表现有 **123 项**。前八个匹配项保持原顺序：`Cargo.toml`、`Cargo.lock`、`package.json`、`tsconfig.json`、`jsconfig.json`、`index.html`、`style.css`、`styles.css`。追加内容覆盖受支持的项目清单、源码扩展名以及 Jenkinsfile / Rakefile 根路径。

扩展推荐的宿主侧需要配套匹配协议：最多 128 项，支持精确项目相对路径和 `**/*.ext` 形式的简单扩展名条件。扩展名条件查询宿主已有文件索引，不新增任意递归 glob 扫描；`.c++`、`.h++` 与大写 C / H 后缀可被接受，宿主索引按不区分大小写统计扩展名。Jenkinsfile / Rakefile 保持精确根路径，不使用未定义的 `**/文件名` 模式。

完整 123 项市场推荐需要官方 registry 扩展规则与宿主补丁共同支持。截至 2026-12-14，[官方校验规则](https://github.com/l0ng-ai/openidea-plugins/blob/7a33267a3af2d054acabc2097097e15cdd378173/scripts/registry.py)仍限制 `MAX_SUGGEST = 8`，只允许精确项目相对路径，禁止 glob；[Atlas 官方条目](https://github.com/l0ng-ai/openidea-plugins/blob/7a33267a3af2d054acabc2097097e15cdd378173/plugins/treedeep.atlas.toml)实际只有 `Cargo.toml`、`Cargo.lock` 两个 Rust 标记。仅更新宿主不会扩展这份官方列表。registry 协议需要官方维护者单独支持，本轮版本追加应保留已接受的推荐列表，不修改官方策略或绕过 base 分支 CI 校验。

旧宿主最多保留前八个有效精确路径，不支持新增扩展名条件。Atlas 已具备新语言分析能力，不表示市场推荐已扩大；本地候选和宿主提交也不代表官方索引或用户已安装的宿主已经更新。此处不修改历史发行版本、下载地址或 SHA，也不表示已发布到市场。

## 回归入口

专用集成测试覆盖多文件、导入别名、明确调用、未知 receiver、歧义定义、注释 / 字符串、Unicode、错误语法、批次上下文、按需身份与预算。PHP、C#、Dart、Swift、Scala 的测试分别位于 `tests/{php,csharp,dart,swift,scala}_analysis.rs`，其他新增语言有对应测试文件。

`tests/ui-menus.test.js` 检查源码 / 项目清单入口、单目标约束、互斥的脚本清单、命令唯一性、每条 when 的 512 字节限制，以及推荐列表与实际源码识别的同步。`tests/ui-languages.test.js` 检查语言统计、Windows 大写 C / H、配置文件排除与新增节点标签。

开发时先运行目标语言的 Rust 测试与上述两项 Bun 测试。交付前仍需使用 README 所列 WASI SDK 构建 `wasm32-wasip2` 目标，验证所有 C scanner 能在插件目标链接；本机测试成功不能替代该构建。

## 2026-12-14 构建与运行门禁记录

以下为该日期合入 Xcode 清单发现、Odin 歧义调用及设置草稿保护修复后的最终组件验证。Rust 使用已有 WASI SDK 35，目标 `wasm32-wasip2`，release 增量构建完成，Cargo 报告用时 **53.84 秒**。十五种新增语法库（包括 Swift、Elixir 的 scanner）均通过目标编译和链接。

| 检查 | 实测结果 |
| --- | --- |
| Wasm component | 45,831,859 字节（43.71 MiB） |
| 组件 SHA-256 | `9a4eb5a663bd76367172e8c2fe33cd7b7a02cc40e02a61aa8d874391881dfa62` |
| 原生安装规则静态检查 | `openidea-plugin check` 成功，3.126 秒；只验证隔离暂存目录，没有安装或发布 |
| 隔离输入 | 15 个源码文件，每种新增语言一个，共 961 字节 |
| 真实 Wasm 分析 | 15 / 15 完成、归档错误数 0，共 5 次组件入口调用 |
| Wasmtime JIT 编译 | 11.349 秒；属于独立测试工具的实测值，不等同 IDE 启动耗时 |
| 组件分析整轮 | 11.782 秒，包含上述 JIT 编译 |
| 最大连续 fuel 消耗 | 150,883,664 |
| 单个线性内存峰值 | 40,960,000 字节（39.06 MiB） |
| 菜单 / 语言 / 推荐契约测试 | 对应两组 Bun 测试通过；`.c++` / `.h++` 的 when 比较值使用引号，符合宿主词法 |
| 本地推荐候选 | 123 项：47 个精确项目标记、76 个扩展名条件；前 8 项精确路径保持原顺序，未表示官方 registry 已接受 |

本轮 `cargo test --all-targets --locked --offline --no-fail-fast` 退出码 0，57 个测试目标汇总 **752 通过、0 失败、2 默认忽略**。两个忽略项为需要显式指定真实用户项目的检查，以及需要手动参数的性能诊断。最后的 Odin 重名调用回归 9 / 9、Xcode 等按需桥接 9 / 9 和清单回归 15 / 15 另行通过。

前端 Bun 单元测试 **274 / 274** 通过。Chromium 对最终自包含页面的全局模型保存检查 **35 / 35** 通过；相关项目预算 **44 / 44**、总览配置 **17 / 17** 和 AI 范围 **16 / 16** 通过，没有未捕获 JavaScript 错误。这些页面测试使用合成密钥和内存宿主；没有使用真实密钥或调用外部模型。

配套宿主推荐修改的前端定向测试 **43 / 43**、类型检查及新增 Rust 纯筛选模块 **4 / 4** 通过；Atlas 本地候选的 **123 / 123** 推荐标记通过两端实际契约校验。这些检查覆盖本地候选与配套宿主，不代表通过官方 registry 当前的 8 项精确路径规则。宿主的桌面端操作与整套构建仍应在发行集成时验证。

宿主现有门禁来自 `crates/ide-host/src/plugins/market.rs`、`crates/ide-extension/src/package.rs`、`crates/ide-extension/src/point.rs` 及 `crates/ide-plugin/src/types.rs`：市场下载上限 256 MiB，解包总量上限 512 MiB / 10,000 文件，普通调用 5,000,000,000 fuel / 5 秒，后台调用 60 秒，线性内存上限 256 MiB。task 检查点使用 60,000,000,000 的连续 fuel 预算。

8 MiB 的 `MAX_PACKAGE_FILE` 限制作用于 contribution 读取与网页资源；Wasm 在 `PluginEngine::compile` 中单独加载。这次 43.71 MiB component 已通过真实 CLI 的组件与导入接口检查，并在默认线性内存与 fuel 限制下实际完成分析。测试没有提高任何运行额度。

复现脚本为 `tools/wasm-fuel/polyglot-smoke.mjs`：使用 Bun 或 Node 运行，传入 `--cli`、`--harness` 和 `--wasm` 三个实际路径。它只暂存 manifest 所需资源与指定 component，先调用 CLI check，再使用现有 `atlas-fuel-repro` 在隔离目录执行 activate → ready → analyze-project → timer。结果保存在新的 `dist/fuel-repro/polyglot-smoke-*/` 目录，包括 fixture 原文、逐文件哈希、组件 / harness 哈希、实际回包、日志和 `evidence.json`。

这项验证覆盖组件加载、十五种语法解析、批次归档与资源额度。IDE API 由隔离 harness 提供，文件访问限于生成的 fixture，WASI 没有项目外目录或网络权限；它不执行被分析项目，不调用模型，不验证真实 IDE 的页面呈现、授权 UI 或大型项目的性能。
