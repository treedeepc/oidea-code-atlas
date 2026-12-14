//! 模型连接配置属于插件级；源码分析、快照、笔记和阅读视角仍属于各自项目。
//! 仅持久化公开模型参数，真实密钥始终交给宿主的 secrets API。
use super::*;

const KEY: &str = "code-atlas/global-model/v1";
const MAX_BYTES: usize = 8192;

pub(super) fn get() -> Result<Option<AiConfig>> {
    let Some(text) = host::storage::get(KEY)? else {
        return Ok(None);
    };
    if text.len() > MAX_BYTES {
        return Err(BridgeError::new(
            "GLOBAL_MODEL_CONFIG",
            "全局模型配置超过大小限制",
        ));
    }
    let mut config: AiConfig = serde_json::from_str(&text).map_err(|_| {
        BridgeError::new(
            "GLOBAL_MODEL_CONFIG",
            "全局模型配置无法解析，请检查插件存储",
        )
    })?;
    if !matches!(
        config.mode.as_str(),
        "host-agent" | "compatible-api" | "disabled"
    ) || config.endpoint.len() > 4096
        || config.model.len() > 256
        || config.provider_id.len() > 256
        || (!config.secret_name.is_empty() && config.secret_name != ai::SECRET_NAME)
    {
        return Err(BridgeError::new(
            "GLOBAL_MODEL_CONFIG",
            "全局模型配置字段无效",
        ));
    }
    config.secret_name = ai::SECRET_NAME.into();
    Ok(Some(config))
}

pub(super) fn set(config: &AiConfig) -> Result<()> {
    let mut config = config.clone();
    config.secret_name = ai::SECRET_NAME.into();
    let raw = serde_json::to_string(&config)
        .map_err(|_| BridgeError::new("GLOBAL_MODEL_CONFIG", "模型配置无法序列化"))?;
    if raw.len() > MAX_BYTES {
        return Err(BridgeError::new(
            "GLOBAL_MODEL_CONFIG",
            "模型配置超过全局存储大小限制",
        ));
    }
    host::storage::set(KEY, &raw)?;
    if host::storage::get(KEY)?.as_deref() != Some(raw.as_str()) {
        return Err(BridgeError::new(
            "GLOBAL_MODEL_CONFIG",
            "写入后未能核对全局模型配置",
        ));
    }
    Ok(())
}

pub(super) fn is_legacy_config(config: &AiConfig) -> bool {
    // 不让某个旧项目的“关闭 AI”状态意外变成全局禁用。
    config.mode != "disabled"
        && (!config.provider_id.trim().is_empty()
            || !config.endpoint.trim().is_empty()
            || !config.model.trim().is_empty())
}
