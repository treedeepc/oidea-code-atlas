# 统一配置保存验证记录 · 2026-12-14

## 用户可见结果

Atlas 0.1.39 的“分析与 AI”设置窗口仅保留底部右侧一个“保存配置”按钮。一次提交保存全局模型参数、本次输入的密钥和当前项目分析设置；未打开项目时同一按钮只保存全局模型，分析设置不可编辑。密钥留空保留已有值。

全部保存步骤确认成功、且提交后没有继续修改时，反馈为“保存成功”。按钮文字保持“保存配置”。删除单独的“保存分析设置”入口和旧的独立保存说明。

本次没有添加新的 WebView 语言协议；插件介绍与更新日志继续使用既有中英文资源。

## 保存契约

- 打开项目时使用一个完整 `save-config` 请求，不串联两次独立保存。无项目时复用 `save-ai-config`。
- 后端在写入前校验项目、修订号、模型、预算和密钥格式。完整保存要求全局存储权限；只有明确识别的损坏公开配置可通过有效提交修复，权限与读取错误继续阻断。
- 完整成功回执确认项目分析、全局模型、刷新步骤及可选新密钥。全局设置同步给其他内存会话，并停止过时的模型请求。
- 多个宿主存储没有跨存储原子事务。部分失败仍返回错误及已提交的修订和阶段，前端保留草稿；全局写入异常后以实际回读为准，读取未知时不宣称成功。
- 前端维护模型与分析预算各自的编辑代次和指纹；提交之后的新修改不会被旧回执清除。跨项目或关闭项目后的旧回执不覆盖当前项目预算。
- 完整保存也参加全局设置 generation / latest-save 门禁，旧完整回执不能覆盖更新的全局保存。
- 继续使用显式 `type=button` 点击和受保护的 Enter 处理，适配官方 iframe 的 `form-action 'none'` CSP；重复点击、长按及输入法组合按键不会重复提交。

## 后端定向验证

使用官方 SDK 的原生 `MockHost` 与合成数据，原有 21 项和新增 9 项共 **30/30 通过**。

```text
cargo test --locked --offline --jobs 2 --test settings_save --test global_ai_save --test global_model_settings
cargo test --locked --offline --jobs 2 --lib bridge::settings::tests
```

分组为 `settings_save` 11、`global_ai_save` 14、`global_model_settings` 2、私有失败回执测试 3。新增统一保存回归在旧代码上 2 项通过、4 项按预期失败，在最终后端代码上全部通过。仅修改的三份 Rust 文件通过 rustfmt 与差异空白检查，没有重新运行不相关的完整测试集。

全局写异常后“新值／旧值／缺失／损坏／撤权”的检查包含直接调用生产失败回执辅助函数的 Mock 测试，不能将其全部表述为真实宿主存储故障注入。

后端证据：`target/unified-settings-verification/verification.json`、`settings-save-before.log`、`settings-save-after.log`、`settings-receipt-unit.log`。

## 前端与实际浏览器验证

最终 HTML 的定向单元测试为 **109/109 通过**，正式 opaque iframe 核心组 **34/34 通过**。页面大小 **471,318 字节**，SHA-256：

```text
1875555e05a36deb1775fe172bcf262105a0e49399e2af76966b70755dce0b15
```

浏览器实际运行生成后的发布 HTML，使用官方 OpenIDEA v0.1.60 release frame bridge、`sandbox=allow-scripts` 与原始 CSP。父宿主使用合成内存状态和合成密钥存在标记，没有真实模型请求或系统密钥链操作。

核心组验证唯一保存按钮、双范围单请求、短成功提示、失败及部分失败、刷新失败、缺少确认标志、保存期间新编辑、旧项目回执、无项目全局保存、第二 iframe 读回、Enter／输入法／双击以及宽窄屏底部右侧位置。新增全局回执顺序门禁用例在旧 guard 上失败，修正后通过。

在最后两行门禁补强之前，设置 46、预算 44、架构图配置 17，共 **107 项补充浏览器检查**通过；对应 HTML 为 `801cf4234a4d19a1658a152ab4057e0af251a4945e16fb3424e19aae28fb2fa1`。这些补充组没有在最终 guard 版本重复运行，不能合称为最终 HTML 的 141 项检查。

最终 `build-web --check` 与 `git diff --check` 通过。首轮新页面初始化选择器问题及测试夹具事件时序问题已修正，失败日志保留，最终单元与 opaque 组无 JavaScript 错误。实际查看宽屏、窄屏与深色设置截图；成功状态显示“保存成功”，底部按钮为“保存配置”。

证据目录：`dist/unified-settings-qa/`，包括 `summary.json`、单元日志、`sandbox/evidence.json`、各组日志和 `sandbox/settings-unified-saved.png`、`settings-unified-narrow.png`。

## WASI 组件与打包绑定

官方 `openidea-plugin build .` 与组件检查通过，插件 API 为 1.23。最终组件大小 **45,836,037 字节**，SHA-256：

```text
596783e09086a2222ccb7b7ca40c38c9f0e885b62a0edb098b4338bdb0fa11cf
```

构建过程中 86 份 Rust、Cargo、清单和当时页面输入保持不变。最后的纯前端门禁补强未修改 Rust、Cargo 或清单。`web/atlas.html` 由清单声明为独立 Web 资源，未嵌入 Rust 组件；最终页面单独经过生成检查、浏览器验证，并在签名包内容检查中与上述最终 HTML 哈希绑定。

构建与包验证证据位于 `target/release-0.1.39-verification/`。签名包应以可信 TreeDeep 发布者公钥验证，并核对所有包内文件与最终源码资源一致；正式发布后从实际下载地址回读并校验包哈希。

## 验证边界

本轮未操作用户已安装 IDE、重启桌面、修改真实授权或读取真实 API 密钥。SDK MockHost 和浏览器合成父宿主的保存回归，不等同于真实宿主配置持久化、系统密钥链或生产模型调用验收。真实桌面安装后的验收仍需单独进行。
