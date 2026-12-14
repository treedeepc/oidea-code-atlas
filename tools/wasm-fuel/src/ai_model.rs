//! Opt-in component smoke host: synthetic secret presence, isolated disk storage,
//! and HTTP restricted to one explicitly supplied IPv4 loopback endpoint.
use super::*;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};

pub struct Fixture {
    pub storage: BTreeMap<String, String>,
    path: PathBuf,
    endpoint: String,
    project_open: bool,
    secret_set: bool,
    stream: Option<TcpStream>,
    status: u16,
    headers: Vec<(String, String)>,
    pub requests: usize,
    timeout_ms: u32,
    available_budget_ms: u128,
    headers_ms: u128,
}

pub fn configured(mode: &str) -> bool {
    matches!(mode, "ai-model-save" | "ai-model-read" | "ai-model-run")
}

impl Fixture {
    pub fn load(mode: &str, output: &Path, endpoint: &str) -> Result<Self> {
        let parent = output
            .parent()
            .ok_or_else(|| err("missing isolated run parent"))?;
        reject_link_ancestors(parent)?;
        let path = parent.join("global-model-fixture.json");
        if path.exists() {
            reject_link_ancestors(&path)?;
        }
        endpoint_address(endpoint)?;
        let saved: serde_json::Value = if path.exists() {
            let bytes = std::fs::read(&path).map_err(err)?;
            if bytes.len() > 64 * 1024 {
                return Err(err("fixture storage too large"));
            }
            serde_json::from_slice(&bytes).map_err(err)?
        } else {
            serde_json::json!({})
        };
        let storage = serde_json::from_value(saved["storage"].clone()).unwrap_or_default();
        Ok(Self {
            storage,
            path,
            endpoint: endpoint.into(),
            project_open: mode == "ai-model-run",
            secret_set: saved["syntheticSecretSet"] == true,
            stream: None,
            status: 0,
            headers: Vec::new(),
            requests: 0,
            timeout_ms: 0,
            available_budget_ms: 0,
            headers_ms: 0,
        })
    }

    fn persist(&self, storage: &BTreeMap<String, String>) -> Result<()> {
        // Only a presence bit is persisted. The only accepted test key is never written.
        let value = serde_json::json!({"storage": storage, "syntheticSecretSet": self.secret_set});
        std::fs::write(&self.path, serde_json::to_vec_pretty(&value).map_err(err)?).map_err(err)
    }
}

fn endpoint_address(endpoint: &str) -> Result<(SocketAddr, String)> {
    let tail = endpoint
        .strip_prefix("http://127.0.0.1:")
        .ok_or_else(|| err("AI fixture only permits explicit IPv4 loopback HTTP"))?;
    let (port, path) = tail
        .split_once('/')
        .ok_or_else(|| err("missing fixture endpoint path"))?;
    let port: u16 = port.parse().map_err(err)?;
    if port == 0 || !matches!(path, "v1/chat/completions" | "v1/responses") {
        return Err(err("unexpected loopback endpoint"));
    }
    Ok((SocketAddr::from(([127, 0, 0, 1], port)), format!("/{path}")))
}

fn field<'a>(value: &'a Val, key: &str) -> Result<&'a Val> {
    let Val::Record(fields) = value else {
        return Err(err("expected request record"));
    };
    fields
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value)
        .ok_or_else(|| err(format!("missing field {key}")))
}
fn bytes(value: &Val) -> Result<Vec<u8>> {
    let Val::List(items) = value else {
        return Err(err("expected bytes"));
    };
    items
        .iter()
        .map(|item| {
            if let Val::U8(n) = item {
                Ok(*n)
            } else {
                Err(err("bad byte"))
            }
        })
        .collect()
}
fn header_values(value: &Val) -> Result<Vec<(String, String)>> {
    let Val::List(items) = value else {
        return Err(err("expected headers"));
    };
    items
        .iter()
        .map(|item| {
            Ok((
                text(field(item, "name")?)?.into(),
                text(field(item, "value")?)?.into(),
            ))
        })
        .collect()
}

fn open_stream(c: &mut StoreContextMut<'_, State>, request: &Val) -> Result<Val> {
    let url = text(field(request, "url")?)?.to_owned();
    let method = text(field(request, "method")?)?;
    let fixture = c.data().ai_model.as_ref().unwrap();
    if url != fixture.endpoint || method != "POST" || !fixture.secret_set {
        return Err(err("unapproved fixture request"));
    }
    let (address, path) = endpoint_address(&url)?;
    let timeout = match field(request, "timeout-ms")? {
        Val::Option(Some(value)) => {
            if let Val::U32(n) = **value {
                n
            } else {
                return Err(err("bad timeout"));
            }
        }
        _ => 30_000,
    };
    if timeout == 0 || timeout > 30_000 {
        return Err(err("fixture timeout outside expected bounds"));
    }
    let body = match field(request, "body")? {
        Val::Option(Some(value)) => bytes(value)?,
        _ => return Err(err("missing model request body")),
    };
    if body.len() > 128 * 1024 {
        return Err(err("fixture context too large"));
    }
    let request_json: serde_json::Value = serde_json::from_slice(&body).map_err(err)?;
    if request_json["model"] != "fixture-model" || request_json["stream"] != true {
        return Err(err("unexpected fixture model or stream mode"));
    }
    let headers = header_values(field(request, "headers")?)?;
    if !headers.iter().any(|(name, value)| {
        name.eq_ignore_ascii_case("authorization") && value == "Bearer {{secret:atlas-model-key}}"
    }) {
        return Err(err("component must use the secret placeholder"));
    }
    let remaining = c.data().deadline.saturating_duration_since(Instant::now());
    let wait = Duration::from_millis(u64::from(timeout)).min(remaining);
    {
        let fixture = c.data_mut().ai_model.as_mut().unwrap();
        fixture.requests += 1;
        fixture.timeout_ms = timeout;
        fixture.available_budget_ms = remaining.as_millis();
    }
    let result = (|| -> Result<(TcpStream, u16, Vec<(String, String)>)> {
        if wait.is_zero() {
            return Err(err("call budget exhausted before network"));
        }
        let mut socket = TcpStream::connect_timeout(&address, wait).map_err(err)?;
        socket.set_read_timeout(Some(wait)).map_err(err)?;
        socket.set_write_timeout(Some(wait)).map_err(err)?;
        // Fixed synthetic authorization only, with no reads from the user environment.
        let wire = format!(
            "POST {path} HTTP/1.1\r\nHost: {address}\r\nContent-Type: application/json\r\nAccept: text/event-stream\r\nAuthorization: Bearer atlas-fixture-only\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        socket.write_all(wire.as_bytes()).map_err(err)?;
        socket.write_all(&body).map_err(err)?;
        let mut head = Vec::new();
        let started = Instant::now();
        while !head.ends_with(b"\r\n\r\n") {
            if head.len() >= 16 * 1024 || started.elapsed() >= wait {
                return Err(err("fixture header timeout or bound"));
            }
            let mut byte = [0u8; 1];
            if socket.read(&mut byte).map_err(err)? == 0 {
                return Err(err("fixture closed before headers"));
            }
            head.push(byte[0]);
        }
        c.data_mut().ai_model.as_mut().unwrap().headers_ms = started.elapsed().as_millis();
        let head = String::from_utf8(head).map_err(err)?;
        let mut lines = head.split("\r\n");
        let status = lines
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .ok_or_else(|| err("bad fixture status"))?
            .parse::<u16>()
            .map_err(err)?;
        let headers: Vec<(String, String)> = lines
            .filter_map(|line| line.split_once(':'))
            .map(|(name, value)| (name.into(), value.trim().into()))
            .collect();
        if headers
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("transfer-encoding"))
        {
            return Err(err(
                "fixture must use content-length, not chunked HTTP framing",
            ));
        }
        socket.set_nonblocking(true).map_err(err)?;
        Ok((socket, status, headers))
    })();
    match result {
        Ok((socket, status, headers)) => {
            let fixture = c.data_mut().ai_model.as_mut().unwrap();
            fixture.stream = Some(socket);
            fixture.status = status;
            fixture.headers = headers;
            Ok(ok(Some(resource(c.as_context_mut())?)))
        }
        Err(error) => Ok(failure(
            "failed",
            format!("isolated loopback request failed: {error}"),
        )),
    }
}

// None means use the original fuel host; Some(None) is a handled void import.
pub fn host(
    c: &mut StoreContextMut<'_, State>,
    iface: &str,
    name: &str,
    args: &[Val],
) -> Result<Option<Option<Val>>> {
    let Some(fixture) = c.data().ai_model.as_ref() else {
        return Ok(None);
    };
    let value = match (iface, name) {
        ("invocation", "[method]invocation.project") if !fixture.project_open => {
            Some(Val::Option(None))
        }
        ("storage", "set") => {
            let key = text(&args[0])?.to_owned();
            let value = text(&args[1])?.to_owned();
            if key != "code-atlas/global-model/v1" || value.len() > 8192 {
                return Err(err("unexpected AI fixture storage write"));
            }
            c.data_mut().storage.insert(key, value);
            c.data()
                .ai_model
                .as_ref()
                .unwrap()
                .persist(&c.data().storage)?;
            Some(ok(None))
        }
        ("secrets", "is-set") => Some(Val::Bool(
            text(&args[0])? == "atlas-model-key" && fixture.secret_set,
        )),
        ("secrets", "set") => {
            if text(&args[0])? != "atlas-model-key" || text(&args[1])? != "fixture-synthetic-key" {
                return Err(err("only the declared synthetic key is accepted"));
            }
            c.data_mut().ai_model.as_mut().unwrap().secret_set = true;
            c.data()
                .ai_model
                .as_ref()
                .unwrap()
                .persist(&c.data().storage)?;
            Some(ok(None))
        }
        ("net", "fetch-stream") => Some(open_stream(c, &args[0])?),
        ("net", "[method]response-stream.status") => Some(Val::U16(fixture.status)),
        ("net", "[method]response-stream.headers") => Some(Val::List(
            fixture
                .headers
                .iter()
                .map(|(name, value)| {
                    record(vec![
                        ("name", Val::String(name.clone())),
                        ("value", Val::String(value.clone())),
                    ])
                })
                .collect(),
        )),
        ("net", "[method]response-stream.read") => {
            let maximum = match args.get(1) {
                Some(Val::U32(n)) => (*n as usize).min(64 * 1024),
                _ => 0,
            };
            if maximum == 0 {
                return Err(err("invalid fixture read size"));
            }
            let mut buf = vec![0; maximum];
            let stream = &mut c.data_mut().ai_model.as_mut().unwrap().stream;
            let (length, done) = match stream.as_mut() {
                Some(socket) => match socket.read(&mut buf) {
                    Ok(n) => (n, n == 0),
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => (0, false),
                    Err(error) => return Ok(Some(Some(failure("failed", error)))),
                },
                None => (0, true),
            };
            buf.truncate(length);
            Some(ok(Some(record(vec![
                ("bytes", Val::List(buf.into_iter().map(Val::U8).collect())),
                ("done", Val::Bool(done)),
            ]))))
        }
        ("net", "[method]response-stream.close") => {
            c.data_mut().ai_model.as_mut().unwrap().stream = None;
            None
        }
        _ => return Ok(None),
    };
    Ok(Some(value))
}

fn reply(store: &Store<State>, kind: &str) -> Result<serde_json::Value> {
    view_messages(store.data())?
        .into_iter()
        .rev()
        .find(|message| message["requestId"] == format!("harness-{kind}"))
        .ok_or_else(|| err(format!("missing reply {kind}")))
}
fn successful(store: &Store<State>, kind: &str) -> Result<serde_json::Value> {
    let message = reply(store, kind)?;
    if message["ok"] != true {
        return Err(err(format!("{kind} failed: {}", message["error"])));
    }
    Ok(message)
}

pub fn run(
    instance: &Instance,
    store: &mut Store<State>,
    invocation: ResourceAny,
    mode: &str,
    project_id: &str,
) -> Result<()> {
    if mode == "ai-model-save" {
        let endpoint = store.data().ai_model.as_ref().unwrap().endpoint.clone();
        view_request(
            instance,
            store,
            invocation,
            "save-ai-config",
            serde_json::json!({
                "ai":{"mode":"compatible-api","providerId":"","endpoint":endpoint,"model":"fixture-model","secretName":"atlas-model-key"},
                "secretValue":"fixture-synthetic-key"
            }),
        )?;
        let saved = successful(store, "save-ai-config")?;
        if saved["data"]["globalAiUpdate"]["configurationSaved"] != true
            || saved["data"]["globalAiUpdate"]["secretUpdated"] != true
        {
            return Err(err("save was not confirmed"));
        }
    }
    view_request(
        instance,
        store,
        invocation,
        "get-ai-config",
        serde_json::json!({}),
    )?;
    let current = successful(store, "get-ai-config")?;
    let global = &current["data"]["globalAiUpdate"];
    if global["apiSecretSet"] != true
        || global["config"]["model"] != "fixture-model"
        || global["config"]["endpoint"] != store.data().ai_model.as_ref().unwrap().endpoint
    {
        return Err(err("global model did not survive reload"));
    }
    if mode != "ai-model-run" {
        std::fs::write(
            store.data().output.join("ai-model-result.json"),
            serde_json::to_vec_pretty(&serde_json::json!({
                "mode":mode,"projectAvailable":false,"globalConfigConfirmed":true,"reply":current
            }))
            .map_err(err)?,
        )
        .map_err(err)?;
        return Ok(());
    }
    view_request(instance, store, invocation, "ready", serde_json::json!({}))?;
    let ready = successful(store, "ready")?;
    let data = &ready["data"];
    if data["projectId"] != project_id
        || data["workspace"]["config"]["ai"]["model"] != "fixture-model"
    {
        return Err(err("project did not inherit the global model"));
    }
    if data["workspace"]["analyses"]
        .as_array()
        .is_none_or(|items| !items.is_empty())
        || data["workspace"]["requests"]
            .as_array()
            .is_none_or(|items| !items.is_empty())
    {
        return Err(err(
            "fresh project unexpectedly inherited another project's AI history",
        ));
    }
    let node = data["graph"]["nodes"]
        .as_array()
        .and_then(|nodes| {
            nodes
                .iter()
                .find(|node| node["kind"] == "directory" && node["pendingSource"]["path"] == "src")
        })
        .ok_or_else(|| err("unread fixture src directory missing"))?;
    // Finish source preparation in a separate invocation. This ensures that an
    // earlier analysis Task cannot lend its 60-second budget to the AI call.
    view_request(
        instance,
        store,
        invocation,
        "analyze-scope",
        serde_json::json!({
            "projectId":project_id,"projectRoot":ipc(&store.data().logical_root),
            "expectedSnapshotId":data["graph"]["snapshotId"],"nodeId":node["id"],"directoryAnalysis":true
        }),
    )?;
    let mut prepared = None;
    for _ in 0..40 {
        prepared = view_messages(store.data())?
            .into_iter()
            .rev()
            .find(|message| {
                message["data"]["graph"]["nodes"]
                    .as_array()
                    .is_some_and(|nodes| {
                        nodes.iter().any(|node| {
                            node["kind"] == "function"
                                && node["name"] == "fixture_run"
                                && node["source"].is_object()
                        })
                    })
            });
        let task_running = view_messages(store.data())?
            .iter()
            .rev()
            .find(|message| message["data"]["analysisTask"].is_object())
            .is_some_and(|message| message["data"]["analysisTask"]["status"] == "running");
        if prepared.is_some() && !task_running {
            break;
        }
        let Some(timer) = store.data_mut().timers.pop_front() else {
            break;
        };
        let event = Val::Variant(
            "other".into(),
            Some(Box::new(record(vec![
                ("kind", Val::String("timer".into())),
                (
                    "data",
                    Val::String(serde_json::to_string(&timer).map_err(err)?),
                ),
            ]))),
        );
        invoke(
            instance,
            store,
            "event-handler",
            "handle",
            &[Val::List(vec![event]), Val::Resource(invocation)],
        )?;
    }
    let prepared = prepared.ok_or_else(|| err("source function was not prepared"))?;
    let graph = &prepared["data"]["graph"];
    let target = graph["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|node| {
            node["kind"] == "function"
                && node["name"] == "fixture_run"
                && node["source"].is_object()
        })
        .unwrap();
    view_request(
        instance,
        store,
        invocation,
        "ai-request",
        serde_json::json!({
            "projectId":project_id,"expectedSnapshotId":graph["snapshotId"],
            "nodeIds":[target["id"]],"kind":"explain","question":"Explain the isolated synthetic source.",
            "createdAt":"2026-12-14T00:00:00Z"
        }),
    )?;
    let submitted = successful(store, "ai-request")?;
    let id = submitted["data"]["request"]["id"]
        .as_str()
        .ok_or_else(|| err("request ID missing"))?
        .to_owned();
    let mut completed = None;
    for _ in 0..200 {
        if let Some(message) = view_messages(store.data())?
            .into_iter()
            .rev()
            .find(|message| {
                message["data"]["request"]["id"] == id
                    && message["data"]["request"]["status"] == "completed"
            })
        {
            completed = Some(message);
            break;
        }
        let Some(timer) = store.data_mut().timers.pop_front() else {
            break;
        };
        std::thread::sleep(Duration::from_millis(50));
        let event = Val::Variant(
            "other".into(),
            Some(Box::new(record(vec![
                ("kind", Val::String("timer".into())),
                (
                    "data",
                    Val::String(serde_json::to_string(&timer).map_err(err)?),
                ),
            ]))),
        );
        invoke(
            instance,
            store,
            "event-handler",
            "handle",
            &[Val::List(vec![event]), Val::Resource(invocation)],
        )?;
    }
    let completed = completed.ok_or_else(|| err("AI never completed with a validated result"))?;
    let analysis = &completed["data"]["analysis"];
    if completed["data"]["request"]["projectId"] != project_id
        || analysis["requestId"] != id
        || analysis["anchors"].as_array().is_none_or(|anchors| {
            anchors.is_empty()
                || anchors
                    .iter()
                    .any(|anchor| anchor["projectId"] != project_id)
        })
    {
        return Err(err(
            "completed AI result crossed a project or request boundary",
        ));
    }
    if !analysis["markdown"]
        .as_str()
        .is_some_and(|s| s.contains("SYNTHETIC LOOPBACK FIXTURE"))
        || analysis["anchors"]
            .as_array()
            .is_none_or(|anchors| anchors.is_empty())
    {
        return Err(err("missing validated synthetic analysis"));
    }
    view_request(instance, store, invocation, "ready", serde_json::json!({}))?;
    let refreshed = successful(store, "ready")?;
    let persisted = refreshed["data"]["workspace"]["analyses"]
        .as_array()
        .is_some_and(|analyses| analyses.iter().any(|item| item["id"] == analysis["id"]));
    if !persisted {
        return Err(err("completed result was not present in reloaded state"));
    }
    std::fs::write(store.data().output.join("ai-model-result.json"), serde_json::to_vec_pretty(&serde_json::json!({
        "mode":mode,"projectId":project_id,"globalConfigConfirmed":true,"newProjectHistoryEmpty":true,"persistedResult":true,"completed":completed
    })).map_err(err)?).map_err(err)?;
    Ok(())
}

pub fn write_stats(state: &State) -> Result<()> {
    let Some(fixture) = state.ai_model.as_ref() else {
        return Ok(());
    };
    let evidence = serde_json::json!({
        "projectAvailable":fixture.project_open, "httpRequests":fixture.requests,
        "requestTimeoutMs":fixture.timeout_ms,"availableCallBudgetMs":fixture.available_budget_ms,
        "responseHeadersMs":fixture.headers_ms,"syntheticSecretSet":fixture.secret_set,
        "normalFuel":NORMAL,"taskFuel":BACKGROUND,"normalSeconds":5,"taskSeconds":60,
        "peakSegmentFuel":state.peak_segment,"peakLinearMemoryBytes":state.limits.peak,
        "limitation":"Real component, isolated disk-backed storage, synthetic secret presence and loopback HTTP; not the IDE keychain or a live model provider."
    });
    std::fs::write(
        state.output.join("ai-model-runtime.json"),
        serde_json::to_vec_pretty(&evidence).map_err(err)?,
    )
    .map_err(err)
}
