# Atlas

An OpenIDEA plugin.

```sh
cargo test                       # logic, against the SDK's mock host
openidea-plugin build            # → dist/plugin.wasm, validated like an install
openidea-plugin link             # load this folder in the IDE (Settings › Plugins)
```

`plugin.toml` declares the commands, so they appear in Find Action before the
code is loaded, and the capabilities the code needs. `src/lib.rs` implements
them with the `openidea-plugin` SDK.

**官方参考文档：**
https://openidea.sh/zh/plugins/quickstart
https://openidea.sh/zh/plugins/architecture
https://openidea.sh/zh/plugins/manifest
https://openidea.sh/zh/plugins/capabilities
https://openidea.sh/zh/plugins/lifecycle
https://openidea.sh/zh/plugins/guides/commands
https://openidea.sh/zh/plugins/guides/language-features
https://openidea.sh/zh/plugins/guides/diagnostics
https://openidea.sh/zh/plugins/guides/views
https://openidea.sh/zh/plugins/guides/file-actions
https://openidea.sh/zh/plugins/guides/run-targets
https://openidea.sh/zh/plugins/guides/indexing
https://openidea.sh/zh/plugins/guides/database
https://openidea.sh/zh/plugins/guides/mcp
https://openidea.sh/zh/plugins/testing
https://openidea.sh/zh/plugins/publishing/packaging
https://openidea.sh/zh/plugins/publishing/marketplace
https://openidea.sh/zh/plugins/publishing/self-hosted
