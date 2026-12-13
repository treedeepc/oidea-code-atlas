import { array, recordsForSource, analysisIsCurrent, sameAnchor } from "./atlas-core.js";

export function aiScopeNode(node) {
  return Boolean(node && !node.external && ["directory", "module", "package", "target"].includes(node.kind));
}
export function canExplainNode(node) { return Boolean(node?.source || aiScopeNode(node)); }

export function scopeMatchesNode(record, node) {
  if (!aiScopeNode(node)) return false;
  const path = node.kind === "directory" ? node.pendingSource?.path ?? node.qualifiedName ?? "" : node.source?.path ?? "";
  return array(record?.scopeBinding?.scopes).some(scope =>
    scope.nodeId === node.id && scope.kind === node.kind && scope.path === path &&
    scope.packageId === (node.packageId || ""));
}
export function recordsForAiNode(records, node) {
  const sourced = new Set(recordsForSource(records, node?.source).map(record => record.id));
  return array(records).filter(record => sourced.has(record.id) || scopeMatchesNode(record, node));
}
export function aiRecordIsCurrent(record, node, snapshotId, historical, graphNodes) {
  if (!scopeMatchesNode(record, node)) return analysisIsCurrent(record, node?.source, snapshotId, historical);
  return !historical && record.status !== "historical" && record.graphSnapshotId === snapshotId &&
    array(record.anchors).length > 0 && array(record.anchors).every(anchor =>
      array(graphNodes).some(candidate => sameAnchor(candidate.source, anchor)));
}
export function scopeCoverageText(record) {
  const binding = record?.scopeBinding;
  if (!binding) return "";
  const names = array(binding.scopes).map(scope => scope.name || scope.path).join("、");
  return names + " · 引用 " + binding.evidenceFiles + " 份源码 / 已发现至少 " + binding.filesDiscovered +
    " 个文件 · 已解析 " + (binding.analyzedFiles || 0) + " 份" + (binding.sampled ? " · 部分取样，未覆盖内容保持未知" : "");
}
