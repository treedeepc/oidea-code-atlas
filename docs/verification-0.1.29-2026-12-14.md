# 0.1.29 验证记录

本版本包含分批分析、画布多选、统一 AI 配置保存、目录/模块解读及 AI 状态同步。当前为本地安装验收候选，不创建 GitHub Release，不上传插件市场。

## Runlume 在 4 个目标后停止的原因

真实目录任务的缓存记录为 completed=4、attempted=4、total=1863，没有 budgetExceeded。归档中已接纳 10 个输入、259,555 字节；92 个节点、385 条关系，有效归档约 852,865 字节。用户的累计源码预算为 512 MiB，总图预算为 768 MiB。

根据缓存中的完整文件清单和确定性调度顺序，第 5 个目标为 frontend/src/main.tsx，磁盘大小仅 531 字节。停止发生在输入计划阶段，尚未解析这个目标，也未进入输出图的预算验收。

旧 scope::planned_inputs 要求 demand::context_paths 返回的 clipped=false。静态导入会形成传递邻居闭包；达到 32 个源码、8 个清单或 8 MiB 输入窗口时，目录任务不断缩小目标数量，最后即使只剩一个目标仍停止。该判断在 585aa65 的分片归档改造中引入，不是旧项目配置迁移失败。

固定 Runlume Git 提交 345f153e036b319424175d120bad031313039d62，从 Git 仅提取源码与清单到隔离目录，共 1,857 个源码及 4 个清单。数量比真实工作区任务少 6；本次没有读取未提交内容来解释差异。旧组件 d01a0432a0675f91cde1d9c49dbfb2ada46b5721071eef768f3c4d20376edc32 在 full 入口同样停在 4/1857，原文相同。组件退出码为 0，没有 fuel trap；峰值连续 fuel 为 4,330,148,104，线性内存峰值 28,442,624 字节。此失败基线保留为 runlume-context-baseline-0129。

## 修复规则

- 先接纳目标及其真实包身份和最近语言配置，再利用剩余窗口准备有限邻居。
- 只进行一次有界上下文计划；可选邻居不足记录 context-incomplete，允许后续目标继续处理。
- 目标或必要配置真实超限、不可读时保留准确原因。未保存编辑器内容按实际字节检查；可选邻居变大时可以省略，不能改用旧磁盘文本。
- 配置缺失的邻居不参与分析，不回退到不适用的包或别名配置。最近包、最近 tsconfig/jsconfig 和 Rust 祖先 Cargo 清单保留真实身份。
- 上下文不完整只影响关系覆盖，不污染目标发现清单的 discoveryLimited 标志，避免后续分片提交出现 STATE_CHANGED。
- 单批输入仍为 32 个源码、8 个清单、8 MiB；输出工作图与宿主 fuel、deadline、256 MiB 线性内存上限不变。
- 所有目标处理完成与跨文件关系完整分开表示；没有加载的上下文关系继续保持未知。

## 已完成的定向回归

新增 analysis_context_continuation 集成组 12 项全部通过：TS、Vue、HTML 的目录/全项目传递依赖场景分别完成 49/49；12 邻包及配置溢出场景分别完成 15/15；最近配置别名、归档重载覆盖说明、实际输入窗口和 discoveryLimited 均有断言。真实目标超限保留证据，可选未保存邻居超限不会阻止小目标先提交。

harness Python 测试 13 项通过，1 项因 Windows 当前没有创建符号链接权限而跳过；Git 对象模式和路径拒绝逻辑另有覆盖。Wasm 使用固定 Git 输入、独立缓存和 mock 宿主，不启动真实 IDE，不读取真实项目缓存或密钥，不执行项目代码或模型请求。

## 混合 Rust / JavaScript 的跨批身份回归

中间组件 fc1e846e466131446abe0d701c5320e134bb2df83515f0e195efc8269a6d7268 已完成固定 Runlume 1,857 个目标，但分析 Atlas 提交 279b84e3029193e80c76928b52067598b72ff94f 的 125 个目标时，在 108/125 遇到 `STATE_CHANGED: stable record identity changed`。失败记录为 `tests/ui-fixture.js::makeFixture`，没有 fuel trap。

前一批同时携带根 Cargo.toml 与 JavaScript，后一批只有 JavaScript。Cargo catalog 会修改项目展示名，而脚本后备包和项目根节点把这个可变名称写入同一稳定 ID。原有归档校验正确拒绝了不同身份内容；本次没有放宽该校验。

修复把工作区身份名称固定为项目根目录名称，AST 和 AI 原文证据的项目节点、脚本后备包以及根无名 package.json 均使用该稳定来源。显式 Cargo/npm 包名仍来自清单。新增 5 项回归先在旧代码得到 1 过、4 失败，修复后全部通过；其中包含 6 组真实的两批归档提交及目标回读。

分析语义同步升为 `atlas-multilanguage-oxc-0.162-v2`，纳入快照与来源配置指纹；断点配置指纹和按需缓存版本同步升级。不兼容旧断点明确提示重新分析一次，旧归档、配置、笔记与阅读记录不被删除或重写。正常新断点仍支持停止、重载和继续。

升级回归还确认：旧 `graph.json` 不能通过源码哈希一致而绕过语义版本校验；相同 fixture 中的当前语义预览仍可复用。首次目录清单保留升级提示，后续主动刷新重新计算警告。测试使用真实 `analyze-current` 复用路径，并包含旧/当前语义的阴阳性对照。

## 最终组件与本地签名候选

- Rust 组件源码提交：`316357a641fcfebbaf934a02ae660233fd01581c`；最终前端与测试提交：`f6358ea352f6909e301f42f62a5449492a47f355`。
- 版本：0.1.29；签名发布者：treedeep。
- 组件：`dist/plugin.wasm`，4,731,499 字节，SHA256 `252c475829cce970f952b4ad581291e10bcded25f3b29de1c7067c1d3f3bcd82`。
- 固定验证副本：`dist/fuel-repro/stable-identity-252c4758.wasm`。
- 签名包：`dist/treedeep.atlas-0.1.29.oiplugin`，1,615,318 字节，SHA256 `a83133b800abd7efbcf822b4e463d43fbfd4ed861726b326a757faffda539880`。
- `openidea-plugin pack` 与 `check` 均通过，ZIP 完整性通过；32 个条目中的 22 个 web 资源逐字节等于当前源码，包内组件等于上述固定验证副本，不包含项目缓存或私钥。
- 本地 `marketplace/treedeep.atlas.toml` 只记录候选校验值；其下载地址需未来正式发布才生效，本次没有上传该地址、更新官方索引或创建 GitHub Release。

## 本轮代码与界面回归

- 完整 `cargo test --offline`：448 通过、0 失败、2 忽略，共 29 组。忽略项为要求显式指定真实项目环境的诊断，本次用独立 Wasm harness 验证真实固定 Git 输入。
- `cargo clippy --offline --all-targets -- -D warnings`：通过。
- `openidea-plugin build .`：通过；最终前端仅作为 plugin.toml 声明的 web 资源打包，不嵌入 Rust 组件，前端补丁不改变组件 SHA256。
- 最终前端提交的全部 18 个顶层 JS 测试文件：241 通过、0 失败，18,562 个 expect 断言。显式传入 ./tests/ 相对路径，避免匹配 dist 中的旧 fixture。
- 最后补充的阅读向导 AI 状态修复使用实际生效配置，关闭时禁用两处讲解按钮并说明原因；开启后恢复，未保存草稿不提前影响界面。真实 Chrome 的阅读向导 35 项、设置保存 27 项全部通过，无页面错误，新增 7 项状态检查。
- 本轮另外 5 组已验证的界面基线为：停止与生命周期 24、目录任务 19、多选与组拖 20、节点操作 35、概览配置 17。与最后两组结果一起，有落盘日志的 7 组共 177 项检查。此前 AI 目录取样 smoke 的 12 项仅保留工具 stdout 和截图，未计入该日志汇总。
- AI 验证使用模拟宿主、假模型响应和内存 handoff；没有请求真实付费模型。未安装插件或重启用户 IDE。

## 最终验证与交付

最终固定组件的 6 项真实 Wasm 用例全部通过，矩阵 `dist/fuel-repro/252c4758-validation-matrix.json` 中 `allPassed=true`。以下 B 表示十亿 fuel；“整次调用”累加同次调用中的所有合法 fuel 消耗段，“最大段”统计两次宿主任务重置之间的消耗。AI 用例全程禁止 fuel 重置及 deadline 延长。

| 用例及固定输入 | 结果 | 最大整次调用 fuel | 最大 fuel 段 | 线性内存峰值 |
|---|---|---:|---:|---:|
| Atlas 316357a 当前源码 | 126/126，未读 0 | 13.499B | 13.397B | 87.6875 MiB |
| Runlume 345f153e 固定源码 | 1857/1857，未读 0 | 14.443B | 14.283B | 114.5625 MiB |
| 5530ad0 固定 src 目录 | 40/40，未读 0 | 18.396B | 9.710B | 61.25 MiB |
| 315adb9 固定全项目 | 104/104，未读 0 | 15.156B | 15.077B | 91.4375 MiB |
| 严格普通 5B 目录 AI 准备 | 16 份原文证据，未执行 AST 或模型 | 0.359B | 0.359B | 3.5 MiB |
| 最终 f6358ea 完整源码 | 126/126，未读 0 | 13.493B | 13.390B | 89.3125 MiB |

普通调用 5B / 5 秒、后台 60B / 60 秒、256 MiB 线性内存限制保持原值。全部 wrapper / component 退出码为 0，没有 fuel trap 或调用超时。最终源码最大单次调用 3,709 ms；目录 AI 准备最大整次调用 359,036,771 fuel、177 ms，仅进行一次内存假 handoff。

Runlume 的 `completed / attempted / retainedFiles` 均为 1,857。448 个提交批次的序号、blob 长度与 SHA256 已校验；449 个数据分片，21,109 个节点、123,529 条关系，完成版本索引包含 1,857 个源码目标，无批次 budgetExceeded。

归档摘要的 errorCount=256 不是完整错误总数，而是 255 条 module-source 加摘要截断标记。逐批保留诊断的 module-source 为 1,404 个去重条目、46,914 次出现；diagnostic-limit 出现 172 次并报告省略 28,814 条诊断。保留条目中 rust-parse、script-parse、cargo-parse 均为 0，但诊断存在截断，不能据此保证隐藏条目绝无语法错误。30 个批次的 coverage 标记 truncated。完成口径是“全部目标已处理并保留结果、未读为零”；跨文件、外部或未加载上下文的关系完整性仍按实际覆盖说明报告。

### 证据与复现

以下文件均在本地仓库的忽略目录中，不把真实项目源码或缓存提交到 Git：

- `dist/fuel-repro/252c4758-validation-matrix.json`：最终六项矩阵及每项证据路径。
- `dist/fuel-repro/stable-identity-252c4758-runlume-full-diagnostics.json`：Runlume 归档与诊断核验。
- `dist/stable-identity-qa/rust-all-final.log`、`clippy-all-final.log`：完整 Rust 回归。
- `dist/guide-ai-state-qa/frontend-final.log`：最终 18 文件前端回归。
- `dist/guide-ai-state-qa/reading-guide/result.log`、`settings-save/result.log`：最后两组 Chrome 检查。
- `dist/guide-ai-state-qa/package-evidence.json`、`pack-signed.log`、`package-check.log`：最终签名包、组件与 web 资源一致性证据。

可用 `tools/wasm-fuel/run.py`、上述固定组件与提交复现；参数与不执行项目代码的隔离规则见 `tools/wasm-fuel/README.md`。用户更新至本版本后，对这次旧语义任务选择“重新分析”；此后同一分析规则内仍支持停止、重载和继续，不需要删除整个 .atlas。
