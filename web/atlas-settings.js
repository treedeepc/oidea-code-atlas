/** 已保存配置与表单草稿分开；只合并当前项目的一次设置提交所确认的公开状态。 */
export function mergeSettingsUpdate(state, update, entry) {
  const projectId = state?.workspace?.config?.projectId;
  if (entry?.type !== "save-config" || entry.projectId !== projectId || entry.root !== state.projectRoot ||
      !update || update.projectId !== projectId || update.projectRoot !== state.projectRoot ||
      update.config?.projectId !== projectId || !Number.isSafeInteger(update.revision) ||
      update.revision < Number(state.workspace.revision)) return null;
  const cancelled = new Set(Array.isArray(update.cancelledRequestIds) ? update.cancelledRequestIds : []);
  const config = entry.unifiedSettings ? { ...update.config, ai: state.workspace.config.ai } : update.config;
  return { ...state, status: update.settingsRefreshPending ? "stale" : typeof update.status === "string" ? update.status : state.status,
    overview: update.overview || state.overview,
    capabilities: { ...state.capabilities, backend: config.ai?.mode },
    workspace: { ...state.workspace, revision: update.revision, config,
      requests: (state.workspace.requests || []).map(request =>
        cancelled.has(request.id) && ["pending", "handed-off", "streaming"].includes(request.status) ?
          { ...request, status: "cancelled", apiAuthorization: null, error: "AI 配置已更改，旧请求停止接收。" } : request) } };
}
export function settingsBackendLabel(config) {
  return config?.mode === "compatible-api" ? "独立兼容 API" + (config.model ? " · " + config.model : "") :
    config?.mode === "disabled" ? "AI 已关闭" :
      "IDE Agent" + (config?.providerId ? " · " + config.providerId : "（尚未选择）");
}

/** The authoritative model configuration is plugin-global, including when no project is open. */
export function mergeGlobalSettingsUpdate(state, update) {
  const source = update?.config;
  if (update?.scope !== "global" || !source ||
      !["host-agent", "compatible-api", "disabled"].includes(source.mode) ||
      !["providerId", "endpoint", "model"].every(key => typeof (source[key] ?? "") === "string") ||
      typeof update.apiSecretSet !== "boolean" && update.apiSecretSet !== null) return null;
  const config = { mode: source.mode, providerId: source.providerId || "", endpoint: source.endpoint || "",
    model: source.model || "", secretName: "atlas-model-key" };
  return { ...state,
    workspace: { ...state.workspace, config: { ...state.workspace?.config, ai: config } },
    capabilities: { ...state.capabilities, backend: config.mode, apiSecretSet: update.apiSecretSet },
    overview: { ...state.overview, ...(update.overviewConfig || {}) }
  };
}

/** A combined save succeeds only after both scopes, refresh and any new secret are confirmed. */
export function settingsSaveConfirmed(data, entry) {
  const receipt = data?.settingsSave, update = data?.globalAiUpdate;
  if (entry?.type !== "save-config" || entry.unifiedSettings !== true ||
      !["configurationSaved", "analysisSaved", "globalModelSaved", "refreshCompleted"]
        .every(key => receipt?.[key] === true) || update?.configurationSaved !== true ||
      !mergeGlobalSettingsUpdate({}, update)) return false;
  const submitted = entry.payload?.config?.ai;
  if (!submitted || !["mode", "providerId", "endpoint", "model"].every(key =>
    (update.config[key] || "") === (submitted[key] || ""))) return false;
  return !entry.hasSecret || receipt.secretUpdated === true && update.secretUpdated === true && update.apiSecretSet === true;
}
