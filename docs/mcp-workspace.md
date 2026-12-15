# Code Atlas 0.1.40 MCP 工作区工具

OpenIDEA 的 MCP 服务器为 Atlas 工具添加 `treedeep_atlas__` 前缀。先在 IDE 中选择允许暴露的工具，再通过 `tools/list` 核对当前可用参数。只使用磁盘源码分析时，仍可只启用[第一阶段](mcp-phase1.md)的五个只读工具。原有的 `atlas_context` 与 `atlas_submit` 继续处理 IDE Agent 的结果交接。

## 从项目到画布

1. 用空对象调用 `atlas_status`，取得当前调用项目的 `projectId`。
2. 调用 `atlas_analysis`，提交 `{"projectId":"项目 ID","action":"initialize"}`。首次进入会加载工作区并建立目录清单，可能恢复本地归档。记录响应顶层的 `snapshotId` 和 `revision`。
3. 调用 `atlas_workspace`，提交 `{"projectId":"项目 ID","action":"nodes","query":"src"}`。从 `data.items` 的 `pendingSource.path` 找到文件或目录节点。分页用 `offset`、`limit` 和返回的 `data.nextOffset`。
4. 下面的参数供 `atlas_analysis` 使用。将示例中的三个标识符替换成上一步实际返回的值。递归分析目录时保留 `directoryAnalysis`，读取文件时删掉这一项。

~~~json
{
  "projectId": "项目 ID",
  "action": "analyze-scope",
  "expectedSnapshotId": "画布快照 ID",
  "nodeId": "目录节点 ID",
  "directoryAnalysis": true
}
~~~

5. 用 `atlas_workspace` 的 `status` 查看任务进度。每次操作后重新获取快照和修订。目录任务受插件预算及宿主调度限制，提交成功不代表分析已结束。实例被回收后需要重新初始化。
6. 调用 `atlas_graph` 时传入 `projectId`、`expectedSnapshotId` 和 `nodeId`。使用 `path` 时另传 `targetId`。结果仅涉及当前画布的有向边，包含静态分析候选。空结果不排除未分析文件中的关系。

## 操作表

| 工具 | action 和用途 |
| --- | --- |
| atlas_workspace | status、nodes、edges、packages、coverage、select-node、notes、readings、analyses、requests、view、config、overview。读取现有会话，select-node 需画布快照。 |
| atlas_analysis | initialize、refresh、analyze-current、analyze-scope、analyze-project、analysis-resume、analysis-cancel、archive-file-page。取消传 taskId，归档关系页传 path 和可选 cursor。 |
| atlas_graph | callers、callees、impact、path、cycle、context。depth 默认 4，最大 12。调用遍历默认 calls，影响分析默认全部边。可用 edgeKind 过滤。节点最多 100 个，context 支持 budgetBytes，最多 128 KiB。 |
| atlas_navigation | open、focus-current、focus-node、open-source、semantic、expand-dependency、set-window-mode、open-plugin-permissions、open-notification-center。语义查询用 kind 指定 definition、references 或 implementations。依赖展开用 packageId。 |
| atlas_records | save-note、migrate-note、save-analysis-note、save-reading、save-view。传 expectedRevision 和对应的节点或记录。写笔记传 nodeId、title、body 和 expectedSnapshotId，更新时传 noteId。用 record 或 view 提交完整的阅读记录或视图。 |
| atlas_project | export 将成果保存到 .atlas/exports，结果在 data.projectPath。import 接收 bundle 字符串。save-config 使用工作区 config 的完整返回值。后两项需要 expectedRevision。 |
| atlas_assistant | overview-request、ai-request、ai-check-result、ai-cancel、ai-import-result、show-api-authorization-notice、open-authorization-actions。解读传 nodeIds、question 和 kind（explain、architecture、pattern、learn、summary、flow）。结果导入需 requestId、resultText、expectedRevision。 |

## 权限和边界

- 画布快照和只读磁盘快照相互独立。使用画布的操作可以涉及未保存内容、笔记和 AI 结果。请只向可信客户端开放。
- 写入、界面联动和模型调用工具要求宿主确认。AI 请求可能向已配置服务发送源码。模型密钥、端点修改、授权决定和 IDE Agent 的最终发送留在本机界面。视图专用的分片、窗口交接缓存、点击外链和内部回执不作为 MCP 操作。
- 部分窗口、通知、当前编辑器和语言服务操作需要宿主提供相应上下文。收到请求回执仅表示已提交。只读客户端无法初始化画布，可在 IDE 先打开 Atlas。
- 宿主必须在启动插件时声明单项目根隔离能力 mcp.project-root-isolation.v1。缺少该能力时，atlas_status 仅报告隔离不可用，其他 MCP 调用均被拒绝。画布和菜单仍可使用。单独替换插件无法更新宿主。遇到过期修订或快照时，请重新加载后核对用户修改。
