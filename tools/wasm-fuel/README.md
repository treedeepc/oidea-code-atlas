# Atlas 的 Wasm fuel 回归

直接加载正式插件 component，在独立目录分析固定的 40 个 Rust 文件。此工具是独立 Cargo workspace，不参与插件的普通 cargo test，不连接或重启真实 IDE。

## 运行

需要 Rust 工具链、Python 和 Git。显式指定仓库及待测组件：

~~~powershell
python tools/wasm-fuel/run.py --repo . --project-root . --wasm dist/fuel-repro/baseline-plugin.wasm --label baseline --expect fuel-exhausted --offline
python tools/wasm-fuel/run.py --repo . --project-root . --wasm dist/plugin.wasm --label fixed --expect completed --offline
~~~

首次在新机器运行、尚未缓存 Rust 依赖时去掉 --offline。工具默认构建自身，已有对应构建时可加 --skip-build。所有构建输出、fixture、日志和证据保存在被 Git 忽略的 dist/fuel-repro；重复标签的旧结果会移入其 history 子目录。

成功标准：

- fuel-exhausted：真实 Wasm fuel trap，进度停在 4/40，连续区段耗尽 60B，且没有内存越限。
- completed：Wasm 正常返回，任务状态 completed，40/40 全部完成。单纯没有 trap、但任务主动 cancelled 不算通过。

## 固定输入与限制

可另加 --source-commit <提交 SHA> 验证新版本自身源码。工具先把该值解析为精确提交，随后只从这个提交读取源码，并把实际 sourceCommit 与文件哈希写入证据；当前回归要求所选提交仍有 44 个输入文件、40 个 Rust 文件。对照两版组件时保持 sourceCommit 一致，新源码验证单独保存标签。

默认输入固定为提交 5530ad00f0acfa9c5aeac47cd664038aeb53f4ac 的 src/ 与 Cargo.toml，共 44 文件、40 Rust 文件；不会复制真实项目的 .atlas、编辑器内容或凭据。checkout 必须保留该提交的 Git 对象。每轮把完整旧 fixture 移到 dist/fuel-repro/retired-fixtures，再在原路径创建空目录并写入固定的 44 文件；不会保留额外源码。写入前检查祖先和目标路径，启动扫描也拒绝符号链接与 Windows 重解析点。

Wasmtime / WASI 固定为 51.0.1，与 OpenIDEA 0.1.59 的依赖一致。限制复现该宿主的默认配置：

| 项目 | 值 |
|---|---:|
| 普通调用 fuel | 5,000,000,000 |
| task begin/report/is-cancelled 后 fuel | 60,000,000,000 |
| 普通 / 后台 deadline | 5 秒 / 60 秒 |
| 单个 Wasm 线性内存 | 256 MiB |

这些值没有命令行扩容选项。源码依次触发 analyze-current（选中 src）与插件安排的 timer；文件访问限制在隔离 fixture，写操作只允许它的 .atlas。WASI 无预打开目录、环境变量或网络，未实现的业务接口直接报错。

## 证据与边界

每轮保存 label.log、label-fixture.json、label-evidence.json 和组件实际发送的 view 消息。证据包含组件 SHA-256、每个源码文件的 SHA-256、每次调用耗时、最大连续 fuel 消耗、获准线性内存峰值与重组后的最终任务状态。

total_fuel 汇总一整个调用中各检查点之间的消耗，因此可以大于 60B；peak_segment_fuel 才是与连续执行额度比较的指标。fuel 不是秒数。peak_linear_memory_bytes 是资源限制器观察到的最大单个线性内存尺寸，不是宿主 RSS 或累计分配字节。

--project-root 指定组件看到的逻辑项目根，可与真实项目身份及路径长度一致。project.root、selected-paths、find-files 返回逻辑路径；read/stat/write 只把该前缀映射到隔离 fixture，拒绝父级跳转、其它绝对根以及 fixture 内的符号链接/重解析点。它不会读写逻辑根中的真实文件。不传此参数时使用物理 fixture 根，可保留长路径边界用例。

项目 API 使用固定源码快照，编辑器为空、storage 为本轮内存 map、外部依赖不可读。这项测试验证真实组件执行与额度约束，不代替 IDE 的 UI 和授权验收。对照两版时须使用同一 checkout 根目录；根路径长度本身会影响序列化后的字节预算。

原 0.1.27 组件 SHA-256：

~~~text
2a98b4e0174528cd6a1070fd1319bc6c5704317701a9251d6faec730a3e75f43
~~~
