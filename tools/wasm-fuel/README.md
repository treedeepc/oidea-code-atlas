# Atlas 的 Wasm fuel 回归

直接加载正式插件 component，在独立目录分析固定输入。默认 scope 模式分析 40 个 Rust 文件；full 模式分析完整仓库的 104 个源码目标；ai-scope 模式验证未读目录 AI 准备的普通调用预算。此工具是独立 Cargo workspace，不参与插件的普通 cargo test，不连接或重启真实 IDE。

## 运行

需要 Rust 工具链、Python 和 Git。显式指定仓库及待测组件：

~~~powershell
python tools/wasm-fuel/run.py --repo . --project-root . --wasm dist/fuel-repro/baseline-plugin.wasm --label baseline --expect fuel-exhausted --offline
python tools/wasm-fuel/run.py --repo . --project-root . --wasm dist/plugin.wasm --label fixed --expect completed --offline
python tools/wasm-fuel/run.py --repo . --project-root . --mode full --wasm dist/fuel-repro/0.1.28-full-baseline.wasm --label full-baseline --expect working-set-limit --offline
python tools/wasm-fuel/run.py --repo . --project-root . --mode full --wasm dist/plugin.wasm --label full-fixed --expect completed --offline
python tools/wasm-fuel/run.py --repo . --project-root . --mode ai-scope --wasm dist/plugin.wasm --label ai-scope-fixed --expect completed --offline
~~~

首次在新机器运行、尚未缓存 Rust 依赖时去掉 --offline。工具默认构建自身，已有对应构建时可加 --skip-build。所有构建输出、fixture、日志和证据保存在被 Git 忽略的 dist/fuel-repro；重复标签的旧结果会移入其 history 子目录。

成功标准：

- fuel-exhausted：真实 Wasm fuel trap，进度停在 4/40，连续区段耗尽 60B，且没有内存越限。
- working-set-limit：full 模式正常返回，任务因 maxEdgeBytes 的 4 MiB 工作窗口取消，已提交断点与结果均为 2/104；它复现 0.1.28 全项目分析的停止问题。
- completed：Wasm 正常返回，任务状态 completed；scope 为 40/40，full 为 104/104 全部完成。单纯没有 trap、但任务主动 cancelled 不算通过。
- ai-scope 的 completed：ready 返回未读目录，随后实际 ai-request 得到匹配 src 目录和新快照的 ScopeBinding，1–16 个真实 File 锚点、analyzedFiles=0，fake handoff 恰好一次；三个调用分别在合计 5B fuel / 5 秒以内，无 trap、无内存越限。不会等待或执行模型结果。

## JVM 混合项目回归

构建插件后，可用 Node.js 运行固定的 Java / Kotlin / Groovy 混合用例：

~~~powershell
cargo build --manifest-path tools/wasm-fuel/Cargo.toml --locked --target-dir dist/fuel-repro/target
node tools/wasm-fuel/jvm-smoke.mjs --harness dist/fuel-repro/target/debug/atlas-fuel-repro.exe --wasm dist/plugin.wasm
~~~

脚本在独立的新目录中创建 42 个源码文件及 Maven 清单，包含三种语言的互相调用；仅分析源码，不运行 JVM 项目。它校验正式 Wasm 组件完成 42/42、归档无错误、没有 fuel / 内存越限，并保存组件与 harness 哈希、输入指纹、真实 view 回包和测量结果。每次输出新目录，不复用旧缓存。语义边的精确断言在 Rust 的 jvm_analysis 测试中完成。macOS / Linux 的 harness 文件名不带 .exe。

## 固定输入与限制

可另加 --source-commit <提交 SHA> 验证新版本自身源码。工具先把该值解析为精确提交，随后只从这个提交读取源码，并把实际 sourceCommit 与文件哈希写入证据；scope 模式要求所选提交仍有 44 个输入文件、40 个 Rust 文件。对照两版组件时保持 sourceCommit 一致，新源码验证单独保存标签。

full 模式默认固定提交 315adb91c0969ba213610cb1b0a31da649332422，使用 Git 中跟踪的 104 个可分析源码与 4 份 Cargo manifest/lock，共 108 个输入。语言扩展名和 manifest 名称对应 src/language.rs，排除 .atlas、.git、target、node_modules、.gradle、build；不复制工作区未跟踪文件、真实缓存或凭据。full 模式使用 ready → analyze-project → timer 的真实调用序列，默认配置不人工提高工作集或宿主额度。默认或显式选择此固定提交时仍严格检查 108/104。显式使用 --source-commit <新提交 SHA> 时，允许该提交实际跟踪的分析输入数量变化：至少一个源码，分析输入最多 10,000 个；expectedTargets 从真实源码数计算，只有完成全部目标才通过，并在证据记录 inputCount/sourceCount。working-set-limit 基线只允许固定 315adb9 输入，仍严格要求 2/104。

默认输入固定为提交 5530ad00f0acfa9c5aeac47cd664038aeb53f4ac 的 src/ 与 Cargo.toml，共 44 文件、40 Rust 文件；不会复制真实项目的 .atlas、编辑器内容或凭据。checkout 必须保留该提交的 Git 对象。每轮把完整旧 fixture 移到 dist/fuel-repro/retired-fixtures，再在原路径创建空目录并写入固定的 44 文件；不会保留额外源码。写入前检查祖先和目标路径，启动扫描也拒绝符号链接与 Windows 重解析点。

Wasmtime / WASI 固定为 51.0.1，与 OpenIDEA 0.1.59 的依赖一致。限制复现该宿主的默认配置：

| 项目 | 值 |
|---|---:|
| 普通调用 fuel | 5,000,000,000 |
| task begin/report/is-cancelled 后 fuel | 60,000,000,000 |
| 普通 / 后台 deadline | 5 秒 / 60 秒 |
| 单个 Wasm 线性内存 | 256 MiB |

这些值没有命令行扩容选项。scope 依次触发 analyze-current（选中 src）与插件安排的 timer；full 使用上面的全项目调用序列。文件访问限制在隔离 fixture，写操作只允许它的 .atlas。WASI 无预打开目录、环境变量或网络，未实现的业务接口直接报错。

## 另一个仓库的隔离 full 回归

仅 full 模式接受 --source-repo <仓库路径>，同时必须提供 --source-commit <固定提交>。--repo 仍为 Atlas 仓库：所有构建、fixture、日志和证据都位于 Atlas 的 dist/fuel-repro；另一个仓库只作为 Git 对象来源，不读其工作区源码、缓存或环境文件。Git 清单接受 Rust、Web、Java、Kotlin、Groovy 源码（包括普通 .kts / .gradle 脚本与 Jenkinsfile），以及 Cargo.toml、Cargo.lock、package.json、tsconfig.json、jsconfig.json、pom.xml、build.gradle、build.gradle.kts、settings.gradle、settings.gradle.kts；构建清单不重复计为源码目标，拒绝选中输入的 symlink/gitlink 等非普通对象；来源根和输出路径拒绝符号链接与 Windows reparse。

--project-root 只决定组件看到的逻辑项目身份，所有文件访问仍映射到隔离 fixture。实际目标数以固定 Git 提交为准，可能不同于含未提交文件的工作区。

full 的整轮 timer 上限为 max(256, 2×源码数+256)，封顶 20,256；整体进程超时为 max(240, 2×源码数) 秒，封顶 3,600 秒。例如 1,863 个源码给 3,982 次 timer 和 3,600 秒。这里只允许更多独立调用，单次 fuel/deadline 与 256 MiB 内存始终不变；到达整体边界但未完成全部目标仍失败，证据保留实际进度与原因。scope 的 60 timer / 240 秒边界保持不变。

## AI 目录准备的严格普通调用

ai-scope 复用 full 的 Git-only 隔离输入（默认 315adb9，也可指定精确 --source-commit），按 activate → ready → ai-request 调用，目录 ID 和旧快照从 ready 的真实图取得。它只在隔离宿主内存预置固定 fake provider，mock MCP 不可用、Agent handoff 成功；不执行 Agent、不提供网络接口、不读取密钥、不推进 handoff 后的 timer。

此模式从调用开始到结束始终只有 5,000,000,000 fuel 和 5 秒：即使组件调用 task begin/report/is-cancelled，harness 也不会补 fuel 或延长 deadline。scope/full 保持原有 5B/60B 行为，内存仍为 256 MiB；没有扩容参数。实际 view 消息（含分片）用于核对新快照、范围和证据，生成 ai-scope-result.json，Python 验证完整调用 total_fuel 而非仅较小的分段峰值。

## 证据与边界

每轮保存 label.log、label-fixture.json、label-evidence.json 和组件实际发送的 view 消息。证据包含组件 SHA-256、每个源码文件的 SHA-256、每次调用耗时、最大连续 fuel 消耗、获准线性内存峰值与重组后的最终任务状态。

total_fuel 汇总一整个调用中各检查点之间的消耗，因此可以大于 60B；peak_segment_fuel 才是与连续执行额度比较的指标。fuel 不是秒数。peak_linear_memory_bytes 是资源限制器观察到的最大单个线性内存尺寸，不是宿主 RSS 或累计分配字节。

--project-root 指定组件看到的逻辑项目根，可与真实项目身份及路径长度一致。project.root、selected-paths、find-files 返回逻辑路径；read/stat/write 只把该前缀映射到隔离 fixture，拒绝父级跳转、其它绝对根以及 fixture 内的符号链接/重解析点。它不会读写逻辑根中的真实文件。不传此参数时使用物理 fixture 根，可保留长路径边界用例。

项目 API 使用固定源码快照，编辑器为空、storage 为本轮内存 map、外部依赖不可读。这项测试验证真实组件执行与额度约束，不代替 IDE 的 UI 和授权验收。对照两版时须使用同一 checkout 根目录；根路径长度本身会影响序列化后的字节预算。

原 0.1.27 组件 SHA-256：

~~~text
2a98b4e0174528cd6a1070fd1319bc6c5704317701a9251d6faec730a3e75f43
~~~

## 全局模型与 AI 完整结果的真实组件检查

`ai-model-smoke.mjs` 使用真实 Wasm component 与独立的 loopback HTTP 服务，验证全局模型无项目保存、进程重启后的读取，以及两个不同项目复用配置后得到完整 AI 结果。所有输入均为脚本生成的 Python fixture；只有固定合成密钥被接受，磁盘仅记录密钥存在标志，不读取用户密钥或实际 IDE 存储。

先使用本目录的 Cargo manifest 构建 harness，然后运行：

```powershell
node tools/wasm-fuel/ai-model-smoke.mjs --harness <atlas-fuel-repro.exe的实际路径> --wasm <plugin.wasm的实际路径>
```

加 `--protocol responses` 可验证 Responses SSE，默认验证 Chat Completions SSE。服务器仅监听随机的 `127.0.0.1` 端口，响应头实际延迟 6 秒，正文分段发送。组件必须请求 30 秒连接等待，并通过公开 Task 接口取得默认 60 秒调用预算；普通调用仍从 5 秒和 5B fuel 开始，没有提高 Wasm 运行额度。源码准备与 AI 发起分属不同调用，避免目录解析任务替模型连接掩盖普通调用超时。6 秒试验实际验证越过普通 5 秒预算；30 秒为组件请求参数的实测断言，并未等待满 30 秒。

脚本启动新进程检查配置回读；每个项目要求收到组件校验后的 completed 回包、真实源码引用和正式解读，并在同一组件实例再次读取状态确认结果已保存；AI 结果跨进程恢复不在本测试范围内。公开配置保存在本轮生成的 `global-model-fixture.json`，项目结果仍限制在各 fixture 的 `.atlas`。所有进程、逐调用资源测量、消息和汇总都保存到新的 `dist/fuel-repro/ai-model-smoke-*/` 目录。

对确实存在连接超时问题的旧组件可加 `--expect-failure` 保留失败基线；此模式必须已通过无项目保存和新进程回读、实际且仅发出一次 loopback 请求，剩余调用预算不超过 5 秒且低于 6 秒响应延迟，尚未收到响应头且没有完成结果，并从日志确认明确超时。初始化、解析或普通构建失败不能被算作有效失败基线。

这项检查覆盖真实 component、磁盘回读、HTTP 传输、SSE 解析、结果校验及保存。宿主 API 实现为隔离测试程序，不能替代真实 IDE 的系统密钥链、网络授权 UI 或外部模型供应商的连通性验收。原有 scope、full 和 ai-scope 模式继续不提供网络接口。
