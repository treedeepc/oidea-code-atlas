//! Plugin-local reading position and per-chapter AI notes, independent of source graphs.
use super::*;
use openidea_plugin::{NotificationAction, NotificationLevel};

pub(super) struct Job {
    token: String,
    key: String,
    fingerprint: String,
    context: Value,
    analysis: Option<Value>,
    supplement: Option<Value>,
    started: Instant,
    stream: Option<ai::StreamJob>,
    failure: Option<BridgeError>,
}

fn invalid() -> BridgeError {
    BridgeError::new("NOVEL_INPUT", "书籍标识、章节或正文无效")
}

fn search_excerpt(text: &str) -> Result<(&str, bool)> {
    let text = text.trim();
    if text.is_empty() {
        return Err(BridgeError::new(
            "SEARCH_EMPTY",
            "检索返回了空摘要，未保存本次补充。",
        ));
    }
    if text.starts_with("SEARCH_UNAVAILABLE") {
        return Err(BridgeError::new(
            "SEARCH_UNAVAILABLE",
            "模型未能联网检索或没有找到资料。可在本章填写更具体的公开主题后重新分析。",
        ));
    }
    let end = text.floor_char_boundary(24_000);
    Ok((&text[..end], end < text.len()))
}

fn number(v: &Value) -> Result<u64> {
    v.as_u64()
        .filter(|i| (1..=10000).contains(i))
        .ok_or_else(invalid)
}

fn config() -> Result<AiConfig> {
    let missing = || {
        BridgeError::new(
            "AI_CONFIG",
            "请在 Atlas 设置中启用 AI 并保存工具兼容 API 地址、模型和密钥。",
        )
    };
    let saved = global_ai::get()?.ok_or_else(missing)?;
    let config = ai::overview::api_config(&saved).map_err(|_| missing())?;
    if !host::secret_is_set(ai::SECRET_NAME) {
        return Err(missing());
    }
    Ok(config)
}

fn load(key: &str) -> Result<Value> {
    host::storage::get(key)?
        .map(|raw| {
            serde_json::from_str(&raw)
                .map_err(|_| BridgeError::new("NOVEL_STORAGE", "小说记录无法解析"))
        })
        .unwrap_or(Ok(Value::Null))
}

fn save(key: &str, value: &Value) -> Result<()> {
    let raw = value.to_string();
    host::storage::set(key, &raw)?;
    if host::storage::get(key)?.as_deref() != Some(raw.as_str()) {
        return Err(BridgeError::new("NOVEL_STORAGE", "未能核实小说记录写入"));
    }
    Ok(())
}

fn update_excluded_person(key: &str, p: &Value) -> Result<Value> {
    let name = p["name"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.chars().count() <= 120 && !s.contains(char::is_control))
        .ok_or_else(invalid)?;
    let exclude = p["exclude"].as_bool().ok_or_else(invalid)?;
    let mut names = match load(key)? {
        Value::Array(names) => names,
        Value::Null => Vec::new(),
        _ => return Err(BridgeError::new("NOVEL_STORAGE", "人物排除记录无法解析")),
    };
    names.retain(|n| n != name);
    if exclude {
        names.push(json!(name));
    }
    let names = Value::Array(names);
    save(key, &names)?;
    Ok(json!({"excludedPeople":names}))
}

fn update_bookmark(key: &str, p: &Value) -> Result<Value> {
    let chapter = number(&p["chapter"])?;
    let paragraph = number(&p["paragraph"])?;
    let mut marks = match load(key)? {
        Value::Array(marks) => marks,
        Value::Null => Vec::new(),
        _ => return Err(BridgeError::new("NOVEL_STORAGE", "书签记录无法解析")),
    };
    marks.retain(|m| m["chapter"] != chapter || m["paragraph"] != paragraph);
    match p["action"].as_str() {
        Some("set") => {
            let label = p["label"]
                .as_str()
                .filter(|s| s.chars().count() <= 80)
                .ok_or_else(invalid)?;
            marks.push(json!({"chapter":chapter,"paragraph":paragraph,"label":label.trim()}));
            marks.sort_by_key(|m| (m["chapter"].as_u64(), m["paragraph"].as_u64()));
        }
        Some("remove") => {}
        _ => return Err(invalid()),
    }
    let marks = Value::Array(marks);
    save(key, &marks)?;
    Ok(json!({"bookmarks":marks}))
}

fn attach_supplement(analysis: &mut Value, extra: &Value) -> Result<()> {
    let lines = analysis["lines"].as_array_mut().ok_or_else(invalid)?;
    lines.push(json!(extra["text"].as_str().ok_or_else(invalid)?));
    let paragraph = lines.len();
    analysis["sourceEvidence"] = extra["evidence"].clone();
    analysis["webParagraph"] = json!(paragraph);
    Ok(())
}

// Never displace completed notes and their cited sources with an unsuccessful reanalysis.
fn save_pending(job: &Job, reason: String) -> Result<Value> {
    let Some(extra) = &job.supplement else {
        return Err(reason.into());
    };
    let mut result = load(&job.key)?;
    if !result["supplement"].is_null() && result["analysisError"].is_null() {
        return Err(reason.into());
    }
    if result.is_null() {
        result = json!({"summary":"","items":[]});
    }
    result["analysisError"] = json!(BridgeError::from(reason).message);
    result["supplement"] = extra.clone();
    result["webParagraph"] = job.context["webParagraph"].clone();
    save(&job.key, &result)?;
    Ok(json!({"result":result}))
}

fn history(prefix: &str) -> Result<Vec<u64>> {
    let mut ids: Vec<_> = host::storage::keys(prefix)?
        .iter()
        .filter_map(|key| key.strip_prefix(prefix)?.parse::<u64>().ok())
        .filter(|n| (1..=10000).contains(n))
        .collect();
    ids.sort_unstable();
    Ok(ids)
}

impl AtlasBridge {
    pub(super) fn expire_reading(&mut self) {
        if self
            .novel_job
            .as_ref()
            .is_some_and(|j| j.started.elapsed().as_secs() >= 600)
        {
            self.novel_job = None;
        }
    }

    pub(super) fn continue_novel(
        &mut self,
        token: &str,
    ) -> std::result::Result<Option<String>, Error> {
        let job = self
            .novel_job
            .as_mut()
            .filter(|j| {
                j.token == token
                    && j.started.elapsed().as_secs() < 600
                    && j.stream.is_none()
                    && j.failure.is_none()
            })
            .ok_or_else(|| Error::Invalid("阅读分析已失效，请在阅读页重新发起".into()))?;
        let result = (|| -> Result<_> {
            let cfg = config()?;
            if ai::config_fingerprint(&cfg) != job.fingerprint {
                return Err(BridgeError::new("AI_CONFIG", "模型设置已变化，请重新分析"));
            }
            Ok(ai::StreamJob::open("", &cfg, &job.context)?)
        })();
        match result {
            Ok(stream) => job.stream = Some(stream),
            Err(error) => job.failure = Some(error),
        }
        Ok(None)
    }

    pub(super) fn novel_message(&mut self, kind: &str, p: &Value) -> Result<Value> {
        if !self.grants.iter().any(|g| g == "storage") {
            return Err(BridgeError::new(
                "PERMISSION_DENIED",
                "请授予 Atlas 插件存储权限",
            ));
        }
        self.expire_reading();
        if kind == "novel-check-key" {
            ai::check_deepseek_key(&config()?)?;
            return Ok(json!({"accepted":true}));
        }
        if kind == "novel-source" {
            host::open_url(external_link_url(p)?)?;
            return Ok(json!({"opened":true}));
        }
        if kind == "novel-hash" {
            let text = p["text"]
                .as_str()
                .filter(|t| t.len() <= 300000)
                .ok_or_else(invalid)?;
            return Ok(json!({"hash":content_hash(text)}));
        }
        let book = p["book"]
            .as_str()
            .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or_else(invalid)?;
        let base = format!("code-atlas/novel/v1/{book}/");
        let prefix = format!("{base}chapter/");
        let position = format!("{base}position");
        let bookmarks = format!("{base}bookmarks");
        let excluded = format!("{base}excluded-people");
        match kind {
            "novel-load" => {
                return Ok(json!({
                    "position":load(&position)?,
                    "chapters":history(&prefix)?,
                    "bookmarks":load(&bookmarks)?,
                    "excludedPeople":load(&excluded)?
                }));
            }
            "novel-exclude-person" => return update_excluded_person(&excluded, p),
            "novel-bookmark" => return update_bookmark(&bookmarks, p),
            // Private reflections are never part of the chapter/ AI context prefix.
            "novel-reflection" => {
                let chapter = number(&p["chapter"])?;
                let key = format!("{base}reflection/{chapter}");
                if let Some(value) = p.get("text") {
                    let text = value
                        .as_str()
                        .filter(|s| s.chars().count() <= 10000)
                        .ok_or_else(invalid)?;
                    save(&key, &json!(text))?;
                    return Ok(json!({"saved":true}));
                }
                return Ok(json!({"text":load(&key)?}));
            }
            "novel-progress" => {
                let chapter = number(&p["chapter"])?;
                let ratio = p["ratio"]
                    .as_f64()
                    .filter(|n| (0.0..=1.0).contains(n))
                    .ok_or_else(invalid)?;
                let names = p["names"]
                    .as_str()
                    .filter(|s| s.len() <= 2000)
                    .ok_or_else(invalid)?;
                save(
                    &position,
                    &json!({"chapter":chapter,"ratio":ratio,"names":names}),
                )?;
                return Ok(json!({"saved":true}));
            }
            "novel-notes" => {
                let ids = p["chapters"]
                    .as_array()
                    .filter(|a| a.len() <= 12)
                    .ok_or_else(invalid)?;
                let mut notes = Vec::new();
                for id in ids {
                    let chapter = number(id)?;
                    notes.push(
                        json!({"chapter":chapter,"result":load(&format!("{prefix}{chapter}"))?}),
                    );
                }
                return Ok(json!({"notes":notes}));
            }
            _ => {}
        }
        let chapter = number(&p["chapter"])?;
        let key = format!("{prefix}{chapter}");
        let token = p["token"]
            .as_str()
            .filter(|s| {
                (12..=100).contains(&s.len())
                    && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
            .ok_or_else(invalid)?;
        if kind == "novel-analyze" {
            if self.novel_job.is_some() {
                return Err(BridgeError::new(
                    "AI_BUSY",
                    "已有阅读分析进行中，请稍后重试",
                ));
            }
            let lines = p["lines"]
                .as_array()
                .filter(|a| {
                    !a.is_empty()
                        && a.len() <= 800
                        && a.iter().all(Value::is_string)
                        && p["lines"].to_string().len() <= 180000
                })
                .ok_or_else(invalid)?;
            let title = p["title"]
                .as_str()
                .filter(|s| s.len() <= 512)
                .ok_or_else(invalid)?;
            let names = p["names"]
                .as_str()
                .filter(|s| s.len() <= 2000)
                .ok_or_else(invalid)?;
            let cfg = config()?;
            let mut previous = Vec::new();
            let mut size = 0;
            for n in history(&prefix)?
                .into_iter()
                .rev()
                .filter(|n| *n < chapter)
                .take(12)
            {
                let note = load(&format!("{prefix}{n}"))?;
                if note["summary"] == "" {
                    continue;
                }
                let threads: Vec<_> = note["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|r| r["kind"] == "thread")
                    .map(|r| json!([r["subject"], r["detail"]]))
                    .take(5)
                    .collect();
                let entry = json!({"chapter":n,"summary":note["summary"],"threads":threads});
                size += entry.to_string().len();
                if size > 18000 {
                    break;
                }
                previous.push(entry);
            }
            previous.reverse();
            let track = p["track"].as_str().unwrap_or("");
            if !matches!(track, "" | "english" | "rust") {
                return Err(invalid());
            }
            let draft = p["draft"].as_str().unwrap_or("");
            if draft.len() > 8000 {
                return Err(invalid());
            }
            let is_history = p["history"] == true && track.is_empty();
            let mut context = json!({"kind":ai::novel::KIND,"track":track,"draft":draft,"history":is_history,"chapter":chapter,"title":title,"lines":lines,"names":names,"previous":previous});
            if !is_history
                && track.is_empty()
                && let Some(rows) = p["localGraph"].as_array()
            {
                let candidates: Vec<_> = rows.iter().take(60).filter_map(|row| {
                    let paragraph = row["paragraph"].as_u64()?;
                    let line = lines.get(paragraph.checked_sub(1)? as usize)?.as_str()?;
                    let subject = row["subject"].as_str()?;
                    let target = row["target"].as_str().unwrap_or("");
                    let detail = row["detail"].as_str().unwrap_or("");
                    if subject.is_empty() || subject.len() > 120 || target.len() > 120
                        || detail.len() > 60 || !line.contains(subject) || !line.contains(target)
                    {
                        return None;
                    }
                    Some(json!({"paragraph":paragraph,"subject":subject,"target":target,"detail":detail}))
                }).collect();
                context["localGraph"] = json!(candidates);
            }
            let mut analysis = None;
            let mut supplement = None;
            if p["search"] == true {
                let query = p["query"]
                    .as_str()
                    .map(str::trim)
                    .filter(|q| !q.is_empty() && q.chars().count() <= 160)
                    .ok_or_else(invalid)?;
                let previous = load(&key)?;
                if previous["analysisError"].is_string() && previous["supplement"]["query"] == query
                {
                    let extra = &previous["supplement"];
                    attach_supplement(&mut context, extra)?;
                    supplement = Some(extra.clone());
                } else {
                    analysis = Some(context);
                    context = json!({"kind":"reading-search","track":track,"history":is_history,"query":query});
                }
            }
            let stream = match ai::StreamJob::open("", &cfg, &context).map_err(BridgeError::from) {
                Ok(stream) => Some(stream),
                Err(e) if e.code == "AI_NETWORK_PERMISSION" => {
                    let origin = ai::endpoint_host(&cfg.endpoint)?;
                    host::notify_with_actions(
                        NotificationLevel::Info,
                        "Atlas：授权阅读分析",
                        &format!(
                            "允许向 {origin} 发送所选第 {chapter} 章、人物名单、学习草稿和前章笔记节选？如已勾选联网，还将检索指定的公开主题。"
                        ),
                        &[
                            NotificationAction::new("授权并继续", "continue-api-request")
                                .argument(format!("novel-{token}")),
                            NotificationAction::new("插件权限", "open-plugin-permissions"),
                        ],
                    )?;
                    None
                }
                Err(e) => return Err(e),
            };
            let waiting = stream.is_none();
            let searched = supplement.is_some();
            host::schedule("atlas-reading-expire", 601000)?;
            self.novel_job = Some(novel::Job {
                token: token.into(),
                key,
                fingerprint: ai::config_fingerprint(&cfg),
                context,
                analysis,
                supplement,
                stream,
                started: Instant::now(),
                failure: None,
            });
            return Ok(json!({"waiting":waiting,"searched":searched}));
        }
        if !matches!(kind, "novel-poll" | "novel-cancel") {
            return Err(invalid());
        }
        if !self
            .novel_job
            .as_ref()
            .is_some_and(|j| j.key == key && j.token == token)
        {
            return Err(BridgeError::new(
                "AI_EXPIRED",
                "阅读分析已结束或超时，请重新发起",
            ));
        }
        let mut job = self.novel_job.take().ok_or_else(invalid)?;
        if kind == "novel-cancel" {
            return Ok(json!({"cancelled":true}));
        }
        if let Some(err) = job.failure.take() {
            return Err(err);
        }
        if let Some(stream) = &mut job.stream
            && let Some(text) = (match stream.poll_text() {
                Ok(update) => update.result,
                Err(err)
                    if err.starts_with("AI_EMPTY_RESULT:") || err.starts_with("AI_TRUNCATED:") =>
                {
                    return save_pending(&job, err);
                }
                Err(err) => return Err(err.into()),
            })
        {
            if let Some(mut analysis) = job.analysis.take() {
                let (excerpt, truncated) = search_excerpt(&text)?;
                let (sources, evidence) = stream.search_sources(&text);
                if sources.is_empty() {
                    return Err(BridgeError::new(
                        "SEARCH_UNVERIFIED",
                        "服务没有返回可用的 HTTPS 来源。请检查当前模型的联网设置，或关闭联网后仅分析材料。",
                    ));
                }
                let cfg = config()?;
                if ai::config_fingerprint(&cfg) != job.fingerprint {
                    return Err(BridgeError::new("AI_CONFIG", "模型配置已变化，请重新分析"));
                }
                let extra = json!({"sources":sources,"evidence":evidence,"text":excerpt,"truncated":truncated,"query":job.context["query"]});
                attach_supplement(&mut analysis, &extra)?;
                job.supplement = Some(extra);
                job.context = analysis;
                job.stream = Some(ai::StreamJob::open("", &cfg, &job.context)?);
                self.novel_job = Some(job);
                return Ok(json!({"waiting":false,"searched":true}));
            }
            let mut result = match ai::novel::parse(&text, &job.context) {
                Ok(result) => result,
                Err(reason) => return save_pending(&job, reason),
            };
            if job.context["localGraph"].is_array() {
                result["reviewedCast"] = job.context["names"].clone();
                // A full-book pass reviews the original text without web search.
                // Keep saved references separate from the new model input.
                if job.supplement.is_none() {
                    let prior = load(&key)?;
                    if prior["supplement"].is_object() {
                        result["supplement"] = prior["supplement"].clone();
                        result["webParagraph"] = prior["webParagraph"].clone();
                    }
                }
            }
            if let Some(extra) = job.supplement {
                result["supplement"] = extra;
                result["webParagraph"] = job.context["webParagraph"].clone();
            }
            save(&key, &result)?;
            return Ok(json!({"result":result}));
        }
        let waiting = job.stream.is_none();
        self.novel_job = Some(job);
        Ok(json!({"waiting":waiting}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openidea_plugin::{HttpResponse, mock::MockHost};
    #[test]
    fn search_failure_and_long_multibyte_summary_are_distinct() {
        assert_eq!(
            search_excerpt(" SEARCH_UNAVAILABLE\n").unwrap_err().code,
            "SEARCH_UNAVAILABLE"
        );
        assert_eq!(search_excerpt("  ").unwrap_err().code, "SEARCH_EMPTY");
        let long = format!("1{}", "汉".repeat(8000));
        let (excerpt, truncated) = search_excerpt(&long).unwrap();
        assert!(truncated);
        assert_eq!(excerpt.len(), 23998);
        assert!(long.starts_with(excerpt));
        assert_eq!(search_excerpt("资料").unwrap(), ("资料", false));
    }

    #[test]
    fn deepseek_flash_stream_uses_final_citations_and_saves_analysis() {
        let host =
            MockHost::install().with_capabilities(&["storage", "secrets", "net:api.deepseek.com"]);
        host.set_secret(ai::SECRET_NAME, "test-key");
        let mut cfg = AtlasConfig::default().ai;
        cfg.mode = "compatible-api".into();
        cfg.endpoint = "https://api.deepseek.com".into();
        cfg.model = "deepseek-flash".into();
        global_ai::set(&cfg).unwrap();
        host.on_fetch(|r| {
            assert_eq!(r.url, "https://api.deepseek.com/chat/completions");
            let body: Value = serde_json::from_slice(r.body.as_ref().unwrap()).unwrap();
            let data = if body.get("tools").is_some() {
                assert_eq!(body["tools"][0]["type"],"deepseek_web_search");
                assert_eq!(body["thinking"]["type"],"disabled");
                assert!(body.get("response_format").is_none());
                assert!(!body.to_string().contains("私有材料"));
                let first = json!({"choices":[{"delta":{"content":"新资料"},"finish_reason":null}]});
                let last = json!({"choices":[{"delta":{"annotations":[{"type":"url_citation","url_citation":{"title":"引用","url":"https://example.org/ref"}}],
                   "server_tool_calls":[{"calls":[{"type":"deepseek_web_search","status":"completed","sources":[{"url":"https://example.org/other"}]}]}]},"finish_reason":"stop"}]});
                format!("data: {first}\n\ndata: {last}\n\ndata: [DONE]\n\n")
            } else {
                assert!(body.to_string().contains("私有材料"));
                assert_eq!(body["response_format"]["type"], "json_object");
                assert!(body["messages"][1]["content"].as_str().unwrap().contains(r#""paragraph":2,"text":"新资料""#));
                assert!(body.to_string().contains("新资料"));
                let text=json!({"summary":"分析","items":[{"kind":"impact","subject":"事件","paragraph":2,"detail":"结果","quote":"新资料"}]});
                let last=json!({"choices":[{"delta":{"content":text.to_string()},"finish_reason":"stop"}]});
                format!("data: {last}\n\n")
            };
            Ok(HttpResponse{status:200,headers:vec![("Content-Type".into(),"text/event-stream".into())],body:data.into_bytes()})
        });
        let mut b = AtlasBridge::default();
        b.activate(&host.context("treedeep.atlas")).unwrap();
        let p = json!({"book":"a".repeat(64),"chapter":1,"token":"test-chapter-123","names":"","lines":["私有材料"],"title":"阅读","history":true,"search":true,"query":"历史"});
        b.novel_message("novel-analyze", &p).unwrap();
        assert_eq!(b.novel_message("novel-poll", &p).unwrap()["searched"], true);
        let result = b.novel_message("novel-poll", &p).unwrap();
        let extra = &result["result"]["supplement"];
        assert_eq!(extra["evidence"], "provider");
        assert_eq!(
            extra["sources"],
            json!([{"url":"https://example.org/ref","title":"引用"}])
        );
        assert_eq!(host.requests().len(), 2);
        assert_eq!(
            b.novel_message("novel-load", &p).unwrap()["chapters"],
            json!([1])
        );
    }

    #[test]
    fn deepseek_auth_failure_stops_before_analysis_and_check_sends_no_content() {
        let host =
            MockHost::install().with_capabilities(&["storage", "secrets", "net:api.deepseek.com"]);
        host.set_secret(ai::SECRET_NAME, "test-key");
        let mut cfg = AtlasConfig::default().ai;
        cfg.mode = "compatible-api".into();
        cfg.endpoint = "https://api.deepseek.com/chat/completions".into();
        cfg.model = "deepseek-flash".into();
        global_ai::set(&cfg).unwrap();
        host.on_fetch(|r| {
            assert!(
                r.headers
                    .iter()
                    .any(|(k, v)| k == "Authorization" && v == "Bearer test-key")
            );
            if r.method == "GET" {
                assert_eq!(r.url, "https://api.deepseek.com/models");
                assert!(r.body.is_none());
                return Ok(HttpResponse {
                    status: 200,
                    headers: vec![],
                    body: vec![],
                });
            }
            let body: Value = serde_json::from_slice(r.body.as_ref().unwrap()).unwrap();
            assert_eq!(body["tools"][0]["type"], "deepseek_web_search");
            assert!(body.get("tool_choice").is_none());
            assert!(!body.to_string().contains("私有正文"));
            Ok(HttpResponse {
                status: 401,
                headers: vec![],
                body: b"private diagnostic".to_vec(),
            })
        });
        let mut b = AtlasBridge::default();
        b.activate(&host.context("treedeep.atlas")).unwrap();
        let p = json!({"book":"a".repeat(64),"chapter":1,"token":"test-chapter-123","names":"","lines":["私有正文"],"title":"阅读","history":true,"search":true,"query":"历史"});
        let error = b.novel_message("novel-analyze", &p).unwrap_err();
        assert_eq!(error.code, "DEEPSEEK_AUTH");
        assert!(error.message.contains("检索资料"));
        assert!(
            !error.message.contains("test-key") && !error.message.contains("private diagnostic")
        );
        assert_eq!(host.requests().len(), 1);
        assert!(b.novel_job.is_none());
        assert_eq!(
            b.novel_message("novel-check-key", &json!({})).unwrap()["accepted"],
            true
        );
        cfg.endpoint = "https://example.org/v1".into();
        global_ai::set(&cfg).unwrap();
        assert!(b.novel_message("novel-check-key", &json!({})).is_err());
        assert_eq!(host.requests().len(), 2);
    }
    #[test]
    fn retry_unmatched_notes_uses_saved_search_and_preserves_old_notes() {
        let host = MockHost::install().with_capabilities(&["storage", "secrets", "net:api.test"]);
        host.set_secret(ai::SECRET_NAME, "test-key");
        let mut cfg = AtlasConfig::default().ai;
        cfg.mode = "compatible-api".into();
        cfg.endpoint = "https://api.test/v1".into();
        cfg.model = "ordinary-chat".into();
        global_ai::set(&cfg).unwrap();
        let calls = std::sync::atomic::AtomicUsize::new(0);
        host.on_fetch(move |r|{
            let step = calls.fetch_add(1,std::sync::atomic::Ordering::SeqCst);
            let body = String::from_utf8_lossy(r.body.as_deref().unwrap());
            let text = if step == 0 {
                "新资料 https://example.org/ref".to_owned()
            } else {
                assert!(body.contains("新资料") && !body.contains("SEARCH_UNAVAILABLE"));
                let quote = if step == 1 {"虚构"} else {"新资料"};
                json!({"summary":"新笔记","items":[{"kind":"event","subject":"事件","paragraph":1,"detail":"过程","quote":quote}]}).to_string()
            };
            let response=json!({"choices":[{"message":{"content":text},"finish_reason":"stop"}]});
            Ok(HttpResponse{status:200,headers:vec![("Content-Type".into(),"application/json".into())],body:response.to_string().into_bytes()})
        });
        let mut b = AtlasBridge::default();
        b.activate(&host.context("treedeep.atlas")).unwrap();
        let p = json!({"book":"a".repeat(64),"chapter":1,"token":"test-chapter-123","lines":["材料"],"names":"","title":"阅读","history":true,"search":true,"query":"历史"});
        let key = format!("code-atlas/novel/v1/{}/chapter/1", "a".repeat(64));
        save(&key, &json!({"summary":"原笔记","items":[]})).unwrap();
        b.novel_message("novel-analyze", &p).unwrap();
        b.novel_message("novel-poll", &p).unwrap();
        let partial = b.novel_message("novel-poll", &p).unwrap();
        assert_eq!(partial["result"]["summary"], "原笔记");
        assert!(load(&key).unwrap()["analysisError"].is_string());
        assert_eq!(
            b.novel_message("novel-analyze", &p).unwrap()["searched"],
            true
        );
        let result = b.novel_message("novel-poll", &p).unwrap();
        assert_eq!(result["result"]["items"][0]["paragraph"], 2);
        assert_eq!(host.requests().len(), 3);
        assert!(load(&key).unwrap()["analysisError"].is_null());
    }

    #[test]
    fn chat_search_accepts_base_address_and_keeps_unverified_links_labelled() {
        let host = MockHost::install().with_capabilities(&["storage", "secrets", "net:api.test"]);
        host.set_secret(ai::SECRET_NAME, "test-key");
        let mut cfg = AtlasConfig::default().ai;
        cfg.mode = "compatible-api".into();
        cfg.endpoint = "https://api.test/v1".into();
        cfg.model = "ordinary-chat".into();
        global_ai::set(&cfg).unwrap();
        host.on_fetch(|r|{
            assert_eq!(r.url,"https://api.test/v1/chat/completions");
            let body: Value=serde_json::from_slice(r.body.as_ref().unwrap()).unwrap();
            let text=if body["messages"][0]["content"].as_str().unwrap().contains("SEARCH_UNAVAILABLE"){
                assert!(!body.to_string().contains("私有材料"));
                "补充说明 [出处](https://example.org/report)".to_owned()
            } else {
                assert!(body.to_string().contains("sourceEvidence"));
                json!({"summary":"概述","items":[{"kind":"event","subject":"事件","paragraph":2,"detail":"结果","quote":"补充说明"}]}).to_string()
            };
            let response=json!({"choices":[{"message":{"content":text},"finish_reason":"stop"}]});
            Ok(HttpResponse{status:200,headers:vec![("Content-Type".into(),"application/json".into())],body:response.to_string().into_bytes()})
        });
        let mut b = AtlasBridge::default();
        b.activate(&host.context("treedeep.atlas")).unwrap();
        let p = json!({"book":"a".repeat(64),"chapter":1,"token":"test-chapter-123","names":"","lines":["私有材料"],"title":"阅读","history":true,"search":true,"query":"历史"});
        b.novel_message("novel-analyze", &p).unwrap();
        b.novel_message("novel-poll", &p).unwrap();
        let result = b.novel_message("novel-poll", &p).unwrap();
        assert_eq!(result["result"]["supplement"]["evidence"], "text");
        assert_eq!(host.requests().len(), 2);
    }
    #[test]
    fn reflections_are_private_and_independent_by_book_and_chapter() {
        let host = MockHost::install().with_capabilities(&["storage"]);
        let mut b = AtlasBridge::default();
        b.activate(&host.context("treedeep.atlas")).unwrap();
        let mut p = json!({"book":"a".repeat(64),"chapter":1,"text":"我的读后感"});
        b.novel_message("novel-reflection", &p).unwrap();
        p["text"] = json!("x".repeat(10001));
        assert!(b.novel_message("novel-reflection", &p).is_err());
        p.as_object_mut().unwrap().remove("text");
        let mut fresh = AtlasBridge::default();
        fresh.activate(&host.context("treedeep.atlas")).unwrap();
        assert_eq!(
            fresh.novel_message("novel-reflection", &p).unwrap()["text"],
            "我的读后感"
        );
        assert_eq!(
            fresh.novel_message("novel-load", &p).unwrap()["chapters"],
            json!([])
        );
        p["chapter"] = json!(2);
        assert!(fresh.novel_message("novel-reflection", &p).unwrap()["text"].is_null());
        p["chapter"] = json!(1);
        p["book"] = json!("b".repeat(64));
        assert!(fresh.novel_message("novel-reflection", &p).unwrap()["text"].is_null());
    }
    #[test]
    fn manual_person_exclusions_are_reversible_and_scoped_to_the_book() {
        let host = MockHost::install().with_capabilities(&["storage"]);
        let mut b = AtlasBridge::default();
        b.activate(&host.context("treedeep.atlas")).unwrap();
        let mut p = json!({"book":"a".repeat(64),"name":"方要","exclude":true});
        for _ in 0..2 {
            b.novel_message("novel-exclude-person", &p).unwrap();
        }
        let mut fresh = AtlasBridge::default();
        fresh.activate(&host.context("treedeep.atlas")).unwrap();
        let data = fresh.novel_message("novel-load", &p).unwrap();
        assert_eq!(data["excludedPeople"], json!(["方要"]));
        assert_eq!(data["chapters"], json!([]));
        assert!(
            fresh
                .novel_message("novel-load", &json!({"book":"b".repeat(64)}))
                .unwrap()["excludedPeople"]
                .is_null()
        );
        p["exclude"] = json!(false);
        assert_eq!(
            fresh.novel_message("novel-exclude-person", &p).unwrap()["excludedPeople"],
            json!([])
        );
        p["name"] = json!(" ");
        assert!(fresh.novel_message("novel-exclude-person", &p).is_err());
    }

    #[test]
    fn bookmarks_survive_progress_and_are_scoped_to_the_book() {
        let host = MockHost::install().with_capabilities(&["storage"]);
        let mut b = AtlasBridge::default();
        b.activate(&host.context("treedeep.atlas")).unwrap();
        let mut p =
            json!({"book":"a".repeat(64),"chapter":2,"paragraph":3,"label":"初遇","action":"set"});
        b.novel_message("novel-bookmark", &p).unwrap();
        p["label"] = json!("重逢");
        b.novel_message("novel-bookmark", &p).unwrap();
        p["chapter"] = json!(1);
        p["label"] = json!("");
        b.novel_message("novel-bookmark", &p).unwrap();
        p["names"] = json!("");
        p["ratio"] = json!(0.8);
        b.novel_message("novel-progress", &p).unwrap();
        let mut fresh = AtlasBridge::default();
        fresh.activate(&host.context("treedeep.atlas")).unwrap();
        let loaded = fresh.novel_message("novel-load", &p).unwrap();
        assert_eq!(
            loaded["bookmarks"],
            json!([
                {"chapter":1,"paragraph":3,"label":""},
                {"chapter":2,"paragraph":3,"label":"重逢"}
            ])
        );
        assert_eq!(loaded["position"]["ratio"], 0.8);
        p["action"] = json!("remove");
        let result = fresh.novel_message("novel-bookmark", &p).unwrap();
        assert_eq!(result["bookmarks"].as_array().unwrap().len(), 1);
        p["paragraph"] = json!(0);
        assert!(fresh.novel_message("novel-bookmark", &p).is_err());
        p["book"] = json!("b".repeat(64));
        assert!(fresh.novel_message("novel-load", &p).unwrap()["bookmarks"].is_null());
    }
    #[test]
    fn search_analyze_restore_and_isolate_books() {
        let caps = ["storage", "secrets", "net:api.test"];
        let host = MockHost::install().with_capabilities(&caps);
        host.set_secret(ai::SECRET_NAME, "test-key");
        let mut cfg = AtlasConfig::default().ai;
        cfg.mode = "compatible-api".into();
        cfg.endpoint = "https://api.test/v1/responses".into();
        cfg.model = "test".into();
        global_ai::set(&cfg).unwrap();
        host.on_fetch(|r|{
            let search=String::from_utf8_lossy(r.body.as_deref().unwrap()).contains("web_search");
            let mut output=vec![];
            let mut annotations=vec![];
            let text=if search {
                assert!(!String::from_utf8_lossy(r.body.as_deref().unwrap()).contains("私有材料"));
                output.push(json!({"type":"web_search_call","status":"completed"}));
                annotations.push(json!({"type":"url_citation","title":"资料","url":"https://example.org/article"}));
                "新资料".to_owned()
            }else{
                assert!(String::from_utf8_lossy(r.body.as_deref().unwrap()).contains("新资料"));
                json!({"summary":"分析","items":[{"kind":"impact","subject":"事件","paragraph":2,"detail":"结果","quote":"新资料"}]}).to_string()
            };
            output.push(json!({"type":"message","role":"assistant","content":[{"type":"output_text","text":text,"annotations":annotations}]}));
            let response=json!({"status":"completed","output":output});
            let event=json!({"type":"response.completed","response":response});
            Ok(HttpResponse{status:200,headers:vec![("Content-Type".into(),"text/event-stream".into())],body:format!("data: {event}\n\n").into_bytes()})
        });
        let mut b = AtlasBridge::default();
        b.activate(&host.context("treedeep.atlas")).unwrap();
        let mut p = json!({"book":"a".repeat(64),"chapter":2,"token":"test-chapter-123","names":"李四","ratio":0.5,"lines":["私有材料"],"title":"阅读","history":true,"search":true,"query":"历史事件"});
        b.novel_message("novel-progress", &p).unwrap();
        b.novel_message("novel-analyze", &p).unwrap();
        assert_eq!(b.novel_message("novel-poll", &p).unwrap()["searched"], true);
        assert_eq!(
            b.novel_message("novel-poll", &p).unwrap()["result"]["summary"],
            "分析"
        );
        let mut fresh = AtlasBridge::default();
        fresh.activate(&host.context("treedeep.atlas")).unwrap();
        let loaded = fresh.novel_message("novel-load", &p).unwrap();
        assert_eq!(loaded["position"]["ratio"], 0.5);
        assert_eq!(loaded["chapters"], json!([2]));
        p["chapters"] = json!([2]);
        assert_eq!(
            fresh.novel_message("novel-notes", &p).unwrap()["notes"][0]["result"]["supplement"]["sources"]
                [0]["title"],
            "资料"
        );
        p["book"] = json!("b".repeat(64));
        assert!(fresh.novel_message("novel-load", &p).unwrap()["position"].is_null());
    }
}
