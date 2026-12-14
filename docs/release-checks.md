# 签名包发布前校验

`tools/verify-release.py` 使用 Python 3.11 及以上的标准库，读取**最终签名后的 `.oiplugin`**。它核对 SHA256、ZIP 中 `plugin.toml` 的插件 ID 和版本，并确认清单声明的 Wasm 与 Web View 入口实际存在且非空。默认插件 ID 为 `treedeep.atlas`，版本必须显式传入。

默认仅检查本地文件。只有传入 `--url` 才会执行 HTTP GET，并读取响应体计算 SHA256；最终响应不是 200、字节数不同或摘要不同都会返回非零。脚本不会签名、发布、覆盖安装包、修改索引或用下载结果替换预期摘要。它不代替 SDK 的签名、权限和 API 校验，仍须运行 `openidea-plugin check`。

## 1. 固定最终包与摘要

以下 PowerShell 示例以 0.1.34 为例，路径应指向本次实际签名产物。不要使用 `plugin.wasm` 的摘要、签名前 ZIP 的摘要，或上次同名安装包的摘要。

```powershell
$releasePackage = (Resolve-Path 'dist/treedeep.atlas-0.1.34.oiplugin').Path
python tools/verify-release.py $releasePackage --expected-version 0.1.34
openidea-plugin check $releasePackage
```

将 JSON 输出的 `sha256` 记录进本次交付清单后固定产物。后续验证用**先前已记录**的摘要作为 `--expected-sha256`，以便发现同名文件被重建或替换。任何重新打包或签名都视为新产物，重新完成校验和交付清单记录。

```powershell
$recordedSha = '<交付清单中已记录的 64 位 SHA256>'
python tools/verify-release.py $releasePackage --expected-version 0.1.34 --expected-sha256 $recordedSha
```

`plugin.openidea_api`、`plugin.entries` 会显示包内的 API 要求、Wasm 和 Web View 路径，供交付核对。安装兼容性、签名和 publisher key 以对应 IDE 版本的 `openidea-plugin check` / `index` 结果为准。

## 2. 上传后完整下载比对

正式资产上传完成后，使用实际可下载地址运行同一校验。以下 URL 是 Atlas 的命名约定示例；写在文档里不表示 0.1.34 已上传或地址已可用。

```powershell
$releaseUrl = 'https://github.com/treedeepc/oidea-code-atlas/releases/download/v0.1.34/treedeep.atlas-0.1.34.oiplugin'
python tools/verify-release.py $releasePackage --expected-version 0.1.34 --expected-sha256 $recordedSha --url $releaseUrl
```

脚本跟随正常 HTTP 重定向。成功响应的全部正文必须与本地最终包字节一致；失败时保留原摘要和索引，先核对上传的资产、文件名、版本和发布状态。`--timeout` 可调整单次网络操作超时，默认 30 秒。

临时下载地址也可通过 `--url` 做完整下载比对，测试服务可使用 HTTP。报告不会保存 URL 的查询凭据或重定向产生的签名链接。只有显式检查通过的 HTTPS 地址，且不含 query / fragment，才会生成 `registry_version`；临时 HTTP 地址不生成可发布候选。

## 3. 生成索引候选

真实条目是 `plugins/treedeep.atlas.toml`，使用文件名作为插件 ID。文件顶部 `repository` 指向源码仓库，`suggest` 是项目相对路径提示，版本在 `[[versions]]` 数组中。正式 HTTPS 下载验证成功后，JSON 的 `registry_version` 提供可用于新版本的三个字段：`version`、`package`、`sha256`。

```toml
repository = "https://github.com/treedeepc/oidea-code-atlas"
suggest = ["Cargo.toml", "Cargo.lock"]

# 保留已经登记的历史 versions；以下仅为本次新增块的格式。
[[versions]]
version = "0.1.34"
package = "https://github.com/treedeepc/oidea-code-atlas/releases/download/v0.1.34/treedeep.atlas-0.1.34.oiplugin"
sha256 = "<上述 registry_version.sha256 的真实 64 位值>"
```

此片段包含占位值，不能直接提交。使用成功验证产生的三个字段替换新增块，保留原有版本，避免同一版本重复登记。没有 `remote` 成功结果时，只完成了本地检查，不能报告正式 URL 已可用。

索引仓库中的基础检查命令是：

```sh
python3 -m unittest discover -s scripts -q
python3 scripts/registry.py validate
python3 scripts/registry.py fetch out --mirror https://github.com/l0ng-ai/openidea-plugins/releases/download/index
openidea-plugin check out/treedeep.atlas-0.1.34.oiplugin
openidea-plugin index out --out out/index.json
```

这些命令应在索引仓库的隔离检出中运行，并逐步检查退出状态。`fetch` 会验证**全库所有登记版本**，其他插件的 URL 或 SHA256 错误也会使它失败。工作流的 `set -euo pipefail` 会阻止随后 `check`、`index` 和发布步骤；单个 Atlas 下载成功不等于该次全库签名/API 校验已经完成。不要跳过或关闭摘要校验来获得绿色 CI。

签名 publisher 应为 `treedeep`，公开 key 应与官方 `publishers/treedeep.toml` 的有效 key 对应。使用索引中的 publisher 数据执行 `index`，不在验证工具里读取私钥，也不临时生成不同 key 迎合安装包。

## 4. 对应历史故障

[Registry #3](https://github.com/treedeepc/openidea-plugins/actions/runs/49146491572) 是 fork 的全库定时检查。日志中的失败项是 `stonelayfork.grep-console 0.1.1` 摘要不符和 `winc.themes 0.2.719` 资产不存在；Atlas 0.1.11–0.1.16 的下载与摘要已通过，但后续索引校验未运行。工作流另一个失败来自 fork 关闭了 Issues，Node20 弃用提示本身没有导致 checkout 失败。

截至 2026-12-14，上游这两个条目仍使用原 URL 与摘要；但[官方 index 镜像](https://github.com/l0ng-ai/openidea-plugins/releases/tag/index)仍保留两份历史资产，GitHub 记录的 SHA256 都匹配条目。工作流的镜像地址依赖 `github.repository`，fork 与官方镜像不同。截图中 fork 没有可用副本而回源失败，不能据此认定官方索引也有相同故障，或通过修改旧摘要来接受作者后来上传的不同字节。

该次工作流使用 CLI 0.1.59 / API 1.22。官方 [v0.1.60](https://github.com/l0ng-ai/openidea/releases/tag/v0.1.60) 随后发布，提供 API 1.23 和工作流需要的 Linux CLI。发布时仍须记录实际 `openidea-plugin --version` 输出，确保与目标 IDE/API 一致。

来源：[原工作流](https://github.com/treedeepc/openidea-plugins/blob/891abb147c5358fdd2fa4c841f0b5e97f0b5cb9c/.github/workflows/registry.yml)、[原校验脚本](https://github.com/treedeepc/openidea-plugins/blob/891abb147c5358fdd2fa4c841f0b5e97f0b5cb9c/scripts/registry.py)、[官方 Atlas 条目](https://github.com/l0ng-ai/openidea-plugins/blob/main/plugins/treedeep.atlas.toml)、[官方 publisher](https://github.com/l0ng-ai/openidea-plugins/blob/main/publishers/treedeep.toml)。本次只读调查的脱敏日志与来源 SHA 记录在 `dist/merge-0134/registry/`。

## 工具回归检查

```sh
python -m unittest discover -s tests -p test_release_verify.py -v
```

测试用临时 ZIP 与回环 HTTP 服务验证正确产物、错误身份/版本/摘要、缺失 Web 入口、重复清单、下载内容不符、404 和 206；不会连接外网或改动真实签名包。
