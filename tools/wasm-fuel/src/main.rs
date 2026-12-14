use std::{
    collections::{BTreeMap, VecDeque},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use wasmtime::component::{
    Component, Func, Instance, Linker, Resource, ResourceAny, ResourceTable, Val,
    types::ComponentItem,
};
use wasmtime::{
    Config, Engine, Error, ResourceLimiter, Result, Store, StoreContextMut, StoreLimits,
    StoreLimitsBuilder, UpdateDeadline,
};
use wasmtime_wasi::p2::pipe::MemoryOutputPipe;
use wasmtime_wasi::{WasiCtx, WasiCtxView, WasiView};
const NORMAL: u64 = 5_000_000_000;
const BACKGROUND: u64 = 60_000_000_000;
struct TrackedLimits {
    inner: StoreLimits,
    peak: usize,
    growths: usize,
}
impl ResourceLimiter for TrackedLimits {
    fn memory_growing(
        &mut self,
        current: usize,
        desired: usize,
        maximum: Option<usize>,
    ) -> Result<bool> {
        let allow = self.inner.memory_growing(current, desired, maximum)?;
        if allow {
            self.peak = self.peak.max(desired);
            self.growths += 1;
        }
        Ok(allow)
    }
    fn memory_grow_failed(&mut self, error: Error) -> Result<()> {
        self.inner.memory_grow_failed(error)
    }
    fn table_growing(
        &mut self,
        current: usize,
        desired: usize,
        maximum: Option<usize>,
    ) -> Result<bool> {
        self.inner.table_growing(current, desired, maximum)
    }
    fn table_grow_failed(&mut self, error: Error) -> Result<()> {
        self.inner.table_grow_failed(error)
    }
    fn instances(&self) -> usize {
        self.inner.instances()
    }
    fn tables(&self) -> usize {
        self.inner.tables()
    }
    fn memories(&self) -> usize {
        self.inner.memories()
    }
}
mod ai_model;

struct State {
    wasi: WasiCtx,
    table: ResourceTable,
    limits: TrackedLimits,
    root: PathBuf,
    logical_root: PathBuf,
    output: PathBuf,
    files: Vec<PathBuf>,
    timers: VecDeque<String>,
    storage: BTreeMap<String, String>,
    ai_model: Option<ai_model::Fixture>,
    last_import: String,
    last_remaining: u64,
    active_fuel: u64,
    consumed: u64,
    deadline: Instant,
    call_started: Instant,
    peak_segment: u64,
    call_peak_segment: u64,
    next_resource: u32,
    calls: usize,
    messages: usize,
    strict_normal: bool,
    fake_handoffs: usize,
}
impl WasiView for State {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.wasi,
            table: &mut self.table,
        }
    }
}
fn err(s: impl ToString) -> Error {
    Error::msg(s.to_string())
}
fn text(v: &Val) -> Result<&str> {
    if let Val::String(v) = v {
        Ok(v)
    } else {
        Err(err(format!("expected string: {v:?}")))
    }
}
fn ok(v: Option<Val>) -> Val {
    Val::Result(Ok(v.map(Box::new)))
}
fn failure(kind: &str, message: impl ToString) -> Val {
    Val::Result(Err(Some(Box::new(Val::Variant(
        kind.into(),
        Some(Box::new(Val::String(message.to_string()))),
    )))))
}
fn record(pairs: Vec<(&str, Val)>) -> Val {
    Val::Record(pairs.into_iter().map(|(k, v)| (k.into(), v)).collect())
}
fn ipc(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}
fn resource(mut caller: StoreContextMut<'_, State>) -> Result<Val> {
    let id = caller.data().next_resource;
    caller.data_mut().next_resource += 1;
    Ok(Val::Resource(
        Resource::<()>::new_own(id).try_into_resource_any(&mut caller)?,
    ))
}
fn map_fixture_path(physical: &Path, logical: &Path, raw: &str) -> Result<PathBuf> {
    let requested = Path::new(raw);
    let relative = if requested.is_absolute() {
        requested
            .strip_prefix(logical)
            .map_err(|_| err(format!("outside logical project root: {raw}")))?
    } else {
        requested
    };
    if relative.components().any(|part| {
        matches!(
            part,
            std::path::Component::ParentDir
                | std::path::Component::Prefix(_)
                | std::path::Component::RootDir
        )
    }) {
        return Err(err(format!("fixture escape refused: {raw}")));
    }
    Ok(physical.join(relative))
}

fn redirected(metadata: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_type().is_symlink() || metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

fn reject_link_ancestors(path: &Path) -> Result<()> {
    for candidate in path.ancestors() {
        let metadata = std::fs::symlink_metadata(candidate).map_err(err)?;
        if redirected(&metadata) {
            return Err(err(format!(
                "fixture link refused: {}",
                candidate.display()
            )));
        }
    }
    Ok(())
}

fn safe_path(s: &State, raw: &str) -> Result<PathBuf> {
    let path = map_fixture_path(&s.root, &s.logical_root, raw)?;
    let relative = path.strip_prefix(&s.root).map_err(err)?;
    let mut cursor = s.root.clone();
    for part in relative.components() {
        cursor.push(part);
        match std::fs::symlink_metadata(&cursor) {
            Ok(metadata) => {
                if redirected(&metadata) {
                    return Err(err(format!("fixture link refused: {raw}")));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
            Err(e) => return Err(err(e)),
        }
    }
    Ok(path)
}

fn list_files(root: &Path, at: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    for item in std::fs::read_dir(at).map_err(err)? {
        let item = item.map_err(err)?;
        let p = item.path();
        let metadata = std::fs::symlink_metadata(&p).map_err(err)?;
        if redirected(&metadata) {
            return Err(err(format!("fixture link refused: {}", p.display())));
        }
        if p.file_name().and_then(|x| x.to_str()) == Some(".atlas") {
            continue;
        }
        if metadata.is_dir() {
            list_files(root, &p, out)?;
        } else if metadata.is_file() {
            out.push(p.strip_prefix(root).map_err(err)?.to_path_buf());
        } else {
            return Err(err(format!(
                "non-file fixture entry refused: {}",
                p.display()
            )));
        }
    }
    Ok(())
}
fn stat(path: &Path) -> Val {
    match std::fs::metadata(path) {
        Ok(m) => ok(Some(record(vec![
            (
                "kind",
                Val::Enum(if m.is_dir() { "directory" } else { "file" }.into()),
            ),
            ("size", Val::U64(m.len())),
            ("modified", Val::Option(Some(Box::new(Val::U64(1))))),
        ]))),
        Err(e) => failure("not-found", e),
    }
}
fn host(
    mut c: StoreContextMut<'_, State>,
    iface: &str,
    name: &str,
    args: &[Val],
    result: &mut [Val],
) -> Result<()> {
    let remaining = c.get_fuel()?;
    let summary = if name.ends_with("read-file")
        || name.ends_with("write-file")
        || name.ends_with("find-files")
        || name.ends_with(".stat")
        || name.ends_with(".exists")
    {
        args.iter()
            .find_map(|v| {
                if let Val::String(s) = v {
                    Some(s.as_str())
                } else {
                    None
                }
            })
            .unwrap_or("")
    } else {
        ""
    };
    let delta = c.data().last_remaining.saturating_sub(remaining);
    c.data_mut().last_import = format!("{iface}/{name} {summary}");
    c.data_mut().last_remaining = remaining;
    if delta > 1_000_000 || name.ends_with("read-file") || name.ends_with("write-file") {
        println!(
            "IMPORT call={} {iface}/{name} fuel={remaining} since_last={delta} path={summary}",
            c.data().calls
        );
    }
    if let Some(value) = ai_model::host(&mut c, iface, name, args)? {
        if let Some(value) = value {
            if result.len() != 1 {
                return Err(err("wrong AI fixture result arity"));
            }
            result[0] = value;
        } else if !result.is_empty() {
            return Err(err("missing AI fixture return"));
        }
        return Ok(());
    }
    let value = match (iface, name) {
        ("invocation", "[method]invocation.project") => {
            Some(Val::Option(Some(Box::new(resource(c.as_context_mut())?))))
        }
        ("invocation", "[method]invocation.editor") => Some(Val::Option(None)),
        ("invocation", "[method]invocation.selected-paths") => {
            Some(Val::List(vec![Val::String(ipc(&c
                .data()
                .logical_root
                .join("src")))]))
        }
        ("workspace", "[method]project.root") => {
            Some(ok(Some(Val::String(ipc(&c.data().logical_root)))))
        }
        ("workspace", "[method]project.exists") => {
            let p = safe_path(c.data(), text(&args[1])?)?;
            Some(ok(Some(Val::Bool(p.exists()))))
        }
        ("workspace", "[method]project.stat") => {
            let p = safe_path(c.data(), text(&args[1])?)?;
            Some(stat(&p))
        }
        ("workspace", "[method]project.read-file") => {
            let p = safe_path(c.data(), text(&args[1])?)?;
            Some(match std::fs::read_to_string(&p) {
                Ok(s) if s.len() <= 16 << 20 => ok(Some(Val::String(s))),
                Ok(_) => failure("failed", "read exceeds 16MiB"),
                Err(e) => failure("not-found", e),
            })
        }
        ("workspace", "[method]project.read-bytes") => {
            let p = safe_path(c.data(), text(&args[1])?)?;
            Some(match std::fs::read(&p) {
                Ok(s) if s.len() <= 16 << 20 => {
                    ok(Some(Val::List(s.into_iter().map(Val::U8).collect())))
                }
                Ok(_) => failure("failed", "read exceeds 16MiB"),
                Err(e) => failure("not-found", e),
            })
        }
        ("workspace", "[method]project.write-file") => {
            let p = safe_path(c.data(), text(&args[1])?)?;
            if !p.starts_with(c.data().root.join(".atlas")) {
                return Err(err(format!("unexpected fixture write {}", p.display())));
            }
            std::fs::create_dir_all(p.parent().unwrap()).map_err(err)?;
            std::fs::write(&p, text(&args[2])?).map_err(err)?;
            if p.file_name().and_then(|s| s.to_str()) == Some("analysis-progress.json") {
                let v: serde_json::Value = serde_json::from_str(text(&args[2])?).map_err(err)?;
                println!("PROGRESS {}", v);
            }
            Some(ok(None))
        }
        ("workspace", "[method]project.find-files") => {
            let pattern = text(&args[1])?;
            let glob = globset::GlobBuilder::new(pattern)
                .literal_separator(true)
                .backslash_escape(false)
                .build()
                .map_err(err)?
                .compile_matcher();
            let limit = if let Val::U32(n) = args[2] {
                n.min(10000) as usize
            } else {
                0
            };
            let paths = c
                .data()
                .files
                .iter()
                .filter(|p| glob.is_match(p))
                .take(limit)
                .map(|p| Val::String(ipc(&c.data().logical_root.join(p))))
                .collect();
            Some(ok(Some(Val::List(paths))))
        }
        ("editor", "open-editors") => Some(ok(Some(Val::List(vec![])))),
        ("mcp", "stdio-command") if c.data().strict_normal => Some(Val::Option(None)),
        ("agents", "start-task") if c.data().strict_normal => {
            let Some(Val::Record(fields)) = args.first() else {
                return Err(err("fake handoff requires a task record"));
            };
            let provider = fields
                .iter()
                .find(|(key, _)| key == "provider")
                .map(|(_, value)| value);
            let prompt = fields
                .iter()
                .find(|(key, _)| key == "prompt")
                .map(|(_, value)| value);
            if provider.map(text).transpose()? != Some("fuel-fixture")
                || prompt
                    .map(text)
                    .transpose()?
                    .is_none_or(|value| value.is_empty() || value.len() > 128 * 1024)
            {
                return Err(err("unexpected fake provider or context size"));
            }
            c.data_mut().fake_handoffs += 1;
            // In-memory acknowledgement only: never execute an agent or log its prompt.
            Some(ok(Some(Val::String("isolated-fake-handoff".into()))))
        }
        ("storage", "get") => Some(ok(Some(Val::Option(
            c.data()
                .storage
                .get(text(&args[0])?)
                .map(|s| Box::new(Val::String(s.clone()))),
        )))),
        ("storage", "set") => {
            c.data_mut()
                .storage
                .insert(text(&args[0])?.into(), text(&args[1])?.into());
            Some(ok(None))
        }
        ("events", "schedule") => {
            let id = text(&args[0])?.to_owned();
            c.data_mut().timers.retain(|s| s != &id);
            c.data_mut().timers.push_back(id.clone());
            println!("SCHEDULE {id}");
            Some(ok(None))
        }
        ("events", "cancel-schedule") => {
            let id = text(&args[0])?;
            c.data_mut().timers.retain(|s| s != id);
            None
        }
        ("events", "subscribe" | "subscribe-paths" | "subscribe-paths-with-options") => {
            Some(ok(None))
        }
        ("tasks", "begin" | "[method]task.report" | "[method]task.is-cancelled") => {
            let used = c.data().active_fuel.saturating_sub(remaining);
            if !c.data().strict_normal {
                c.data_mut().consumed += used;
                c.data_mut().peak_segment = c.data().peak_segment.max(used);
                c.data_mut().call_peak_segment = c.data().call_peak_segment.max(used);
                c.data_mut().active_fuel = BACKGROUND;
                c.data_mut().last_remaining = BACKGROUND;
                let deadline = if name == "begin" {
                    c.data().call_started + Duration::from_secs(60)
                } else {
                    Instant::now() + Duration::from_secs(60)
                };
                if deadline > c.data().deadline {
                    c.data_mut().deadline = deadline;
                }
                c.set_fuel(BACKGROUND)?;
            }
            // ai-scope retains the original per-call 5B fuel and 5s deadline at every task checkpoint.
            if name == "begin" {
                println!("TASK_BEGIN {:?} previous_segment_fuel={used}", args);
                Some(resource(c.as_context_mut())?)
            } else if name.ends_with("report") {
                println!("TASK_REPORT {:?} previous_segment_fuel={used}", &args[1..]);
                None
            } else {
                Some(Val::Bool(false))
            }
        }
        ("views", "reveal") => Some(ok(None)),
        ("views", "post-message") => {
            let msg = text(&args[1])?;
            let parsed: serde_json::Value = serde_json::from_str(msg).map_err(err)?;
            c.data_mut().messages += 1;
            let path = c
                .data()
                .output
                .join(format!("message-{:04}.json", c.data().messages));
            std::fs::write(path, msg).map_err(err)?;
            println!(
                "MESSAGE bytes={} event={} type={} keys={:?}",
                msg.len(),
                parsed.get("event").unwrap_or(&serde_json::Value::Null),
                parsed.get("type").unwrap_or(&serde_json::Value::Null),
                parsed.as_object().map(|m| m.keys().collect::<Vec<_>>())
            );
            Some(ok(None))
        }
        ("ui", "notify") => {
            println!("NOTIFY {:?}", args);
            Some(ok(None))
        }
        ("fs", "stat") => match safe_path(c.data(), text(&args[0])?) {
            Ok(p) => Some(stat(&p)),
            Err(_) => Some(failure("not-found", "outside isolated fixture")),
        },
        ("fs", "read-file") => match safe_path(c.data(), text(&args[0])?) {
            Ok(p) => Some(match std::fs::read_to_string(p) {
                Ok(s) => ok(Some(Val::String(s))),
                Err(e) => failure("not-found", e),
            }),
            Err(_) => Some(failure("not-found", "outside isolated fixture")),
        },
        ("fs", "read-dir") => Some(ok(Some(Val::List(vec![])))),
        ("vcs", _) => Some(failure("not-found", "isolated fixture has no Git metadata")),
        _ => return Err(err(format!("UNIMPLEMENTED {iface}/{name} {:?}", args))),
    };
    if let Some(value) = value {
        if result.len() != 1 {
            return Err(err(format!("wrong result arity {iface}/{name}")));
        }
        result[0] = value;
    } else if !result.is_empty() {
        return Err(err(format!("missing return {iface}/{name}")));
    }
    Ok(())
}
use wasmtime::AsContextMut;
fn exported(
    instance: &Instance,
    store: &mut Store<State>,
    iface: &str,
    name: &str,
) -> Result<Func> {
    let key = format!("openidea:plugin/{iface}@1.22.0");
    let (_, i) = instance
        .get_export(&mut *store, None, &key)
        .ok_or_else(|| err(format!("no export {key}")))?;
    let (_, f) = instance
        .get_export(&mut *store, Some(&i), name)
        .ok_or_else(|| err(format!("no {key}/{name}")))?;
    instance
        .get_func(store, &f)
        .ok_or_else(|| err("export not func"))
}
fn invoke(
    instance: &Instance,
    store: &mut Store<State>,
    iface: &str,
    name: &str,
    args: &[Val],
) -> Result<()> {
    let f = exported(instance, store, iface, name)?;
    store.set_fuel(NORMAL)?;
    store.set_epoch_deadline(1);
    let d = store.data_mut();
    d.calls += 1;
    d.active_fuel = NORMAL;
    d.last_remaining = NORMAL;
    d.consumed = 0;
    d.call_peak_segment = 0;
    d.call_started = Instant::now();
    d.deadline = d.call_started + Duration::from_secs(5);
    d.last_import = "call entry".into();
    let call = d.calls;
    println!("CALL_BEGIN {call} {iface}/{name}");
    let start = Instant::now();
    let mut results = vec![Val::Bool(false); f.ty(&*store).results().len()];
    let ret = f.call(&mut *store, args, &mut results);
    let remain = store.get_fuel()?;
    let final_segment = store.data().active_fuel.saturating_sub(remain);
    let total = store.data().consumed + final_segment;
    store.data_mut().peak_segment = store.data().peak_segment.max(final_segment);
    store.data_mut().call_peak_segment = store.data().call_peak_segment.max(final_segment);
    let peak = store.data().call_peak_segment;
    let mem = store.data().limits.peak;
    if let Err(e) = ret {
        eprintln!(
            "CALL_TRAP {call} elapsed_ms={} total_fuel={total} peak_segment_fuel={peak} peak_linear_memory_bytes={mem} fuel_remaining={remain} last_import={} ERROR={e:?}",
            start.elapsed().as_millis(),
            store.data().last_import
        );
        return Err(e);
    }
    println!(
        "CALL_END {call} elapsed_ms={} total_fuel={total} peak_segment_fuel={peak} peak_linear_memory_bytes={mem} fuel_remaining={} results={results:?}",
        start.elapsed().as_millis(),
        store.get_fuel()?
    );
    if results.iter().any(|v| matches!(v, Val::Result(Err(_)))) {
        return Err(err(format!("guest error {results:?}")));
    }
    Ok(())
}

fn view_request(
    instance: &Instance,
    store: &mut Store<State>,
    invocation: ResourceAny,
    kind: &str,
    payload: serde_json::Value,
) -> Result<()> {
    let message = serde_json::json!({
        "requestId": format!("harness-{kind}"), "type": kind, "payload": payload
    });
    invoke(
        instance,
        store,
        "view-provider",
        "handle",
        &[
            Val::String("atlas".into()),
            Val::Variant(
                "message".into(),
                Some(Box::new(Val::String(message.to_string()))),
            ),
            Val::Resource(invocation),
        ],
    )
}

fn view_messages(state: &State) -> Result<Vec<serde_json::Value>> {
    let mut messages = Vec::new();
    let mut chunks: BTreeMap<String, BTreeMap<usize, String>> = BTreeMap::new();
    for index in 1..=state.messages {
        let path = state.output.join(format!("message-{index:04}.json"));
        let message: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path).map_err(err)?).map_err(err)?;
        let data = &message["data"];
        if let (Some(transfer), Some(chunk)) = (data["transferId"].as_str(), data["chunk"].as_str())
        {
            let total = data["total"]
                .as_u64()
                .ok_or_else(|| err("chunk total missing"))? as usize;
            let at = data["index"]
                .as_u64()
                .ok_or_else(|| err("chunk index missing"))? as usize;
            if total == 0 || total > 1024 || at >= total {
                return Err(err("invalid chunk bounds"));
            }
            let rows = chunks.entry(transfer.into()).or_default();
            rows.insert(at, chunk.into());
            if rows.len() == total {
                let joined: String = (0..total).map(|i| rows[&i].as_str()).collect();
                messages.push(serde_json::from_str(&joined).map_err(err)?);
            }
        } else {
            messages.push(message);
        }
    }
    Ok(messages)
}

fn run_ai_scope(
    instance: &Instance,
    store: &mut Store<State>,
    invocation: ResourceAny,
    project_id: &str,
) -> Result<()> {
    view_request(instance, store, invocation, "ready", serde_json::json!({}))?;
    let messages = view_messages(store.data())?;
    let ready = messages
        .iter()
        .rev()
        .find(|message| message["requestId"] == "harness-ready" && message["ok"] == true)
        .ok_or_else(|| err("ready did not return a successful state"))?;
    let data = &ready["data"];
    if data["projectId"] != project_id || data["graph"]["coverage"]["filesAnalyzed"] != 0 {
        return Err(err("ai-scope requires the fresh unread project catalog"));
    }
    let directory = data["graph"]["nodes"]
        .as_array()
        .and_then(|nodes| {
            nodes.iter().find(|node| {
                node["kind"] == "directory"
                    && node["pendingSource"]["kind"] == "directory"
                    && node["pendingSource"]["path"] == "src"
            })
        })
        .ok_or_else(|| err("unread src directory missing"))?;
    let node_id = directory["id"]
        .as_str()
        .ok_or_else(|| err("directory ID missing"))?
        .to_owned();
    let snapshot = data["graph"]["snapshotId"]
        .as_str()
        .ok_or_else(|| err("snapshot missing"))?
        .to_owned();
    view_request(
        instance,
        store,
        invocation,
        "ai-request",
        serde_json::json!({
            "projectId": project_id, "expectedSnapshotId": snapshot,
            "nodeIds": [node_id], "kind":"explain", "question":"Explain this directory from bounded source evidence.",
            "createdAt":"2026-12-13T00:00:00Z"
        }),
    )?;
    let messages = view_messages(store.data())?;
    let reply = messages
        .iter()
        .rev()
        .find(|message| message["requestId"] == "harness-ai-request")
        .ok_or_else(|| err("ai-request reply missing"))?;
    let final_state = messages
        .iter()
        .rev()
        .find(|message| message["data"]["graph"].is_object())
        .ok_or_else(|| err("prepared evidence graph missing"))?;
    let graph = &final_state["data"]["graph"];
    let nodes = graph["nodes"]
        .as_array()
        .ok_or_else(|| err("prepared graph nodes missing"))?;
    let source_nodes: Vec<_> = nodes
        .iter()
        .filter(|node| node["kind"] == "file" && node["source"].is_object())
        .collect();
    let anchors = reply["data"]["request"]["anchors"].as_array();
    let evidence = serde_json::json!({
        "initialProjectId": project_id, "initialSnapshot": snapshot, "scopeNodeId": node_id,
        "scopePath":"src", "reply": reply,
        "finalSnapshot":graph["snapshotId"], "finalFilesAnalyzed":graph["coverage"]["filesAnalyzed"],
        "sourceEvidenceOnly": !source_nodes.is_empty() && source_nodes.iter().all(|node| node["sourceEvidenceOnly"] == true),
        "requestAnchorsPresent": anchors.is_some_and(|anchors| !anchors.is_empty()
            && anchors.iter().all(|anchor| source_nodes.iter().any(|node| &node["source"] == anchor))),
        "fakeHandoffs": store.data().fake_handoffs,
        "strictNormalFuel": store.data().strict_normal,
        "pendingTimersNotExecuted": store.data().timers.len()
    });
    std::fs::write(
        store.data().output.join("ai-scope-result.json"),
        serde_json::to_vec_pretty(&evidence).map_err(err)?,
    )
    .map_err(err)?;
    println!(
        "AI_SCOPE_RESULT ok={} fake_handoffs={} source_files={}",
        reply["ok"],
        store.data().fake_handoffs,
        source_nodes.len()
    );
    if reply["ok"] != true {
        return Err(err(format!(
            "ai-scope preparation failed: {}",
            reply["error"]
        )));
    }
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let wasm = args.get(1).map(String::as_str).unwrap_or("../plugin.wasm");
    let fixture = args.get(2).map(String::as_str).unwrap_or("fixture");
    let output = PathBuf::from(args.get(3).map(String::as_str).unwrap_or("baseline"));
    let mode = args.get(5).map(String::as_str).unwrap_or("scope");
    if !matches!(mode, "scope" | "full" | "ai-scope") && !ai_model::configured(mode) {
        return Err(err(
            "mode must be scope, full, ai-scope, ai-model-save/read/run",
        ));
    }
    let project_id = args.get(6).map(String::as_str).unwrap_or("");
    if mode != "scope" && !project_id.starts_with("project-") {
        return Err(err(
            "full/ai-scope mode requires the logical project's stable ID from run.py",
        ));
    }
    std::fs::create_dir_all(&output).map_err(err)?;
    let fixture_path = std::path::absolute(fixture).map_err(err)?;
    reject_link_ancestors(&fixture_path)?;
    let root = std::fs::canonicalize(fixture_path).map_err(err)?;
    // Canonical Windows extended paths do not match normal IPC spelling; normalize once.
    let root = PathBuf::from(
        root.to_string_lossy()
            .strip_prefix(r"\\?\")
            .unwrap_or(&root.to_string_lossy()),
    );
    let logical_root = args
        .get(4)
        .map(PathBuf::from)
        .unwrap_or_else(|| root.clone());
    if !logical_root.is_absolute()
        || logical_root
            .components()
            .any(|part| matches!(part, std::path::Component::ParentDir))
    {
        return Err(err(
            "logical project root must be absolute without parent traversal",
        ));
    }
    let mut files = Vec::new();
    list_files(&root, &root, &mut files)?;
    files.sort();
    println!(
        "FIXTURE {} logical_root={} files={} mode={mode} wasm={wasm} normal_fuel={NORMAL} background_fuel={BACKGROUND} memory_mib=256",
        root.display(),
        logical_root.display(),
        files.len()
    );
    let mut cfg = Config::new();
    cfg.wasm_component_model(true)
        .consume_fuel(true)
        .epoch_interruption(true)
        .wasm_backtrace_max_frames(std::num::NonZeroUsize::new(20));
    let engine = Engine::new(&cfg)?;
    let weak = engine.weak();
    std::thread::spawn(move || {
        while let Some(e) = weak.upgrade() {
            e.increment_epoch();
            drop(e);
            std::thread::sleep(Duration::from_millis(10));
        }
    });
    let compiled = Instant::now();
    let component = Component::from_file(&engine, wasm)?;
    println!("COMPILED elapsed_ms={}", compiled.elapsed().as_millis());
    let mut linker = Linker::new(&engine);
    wasmtime_wasi::p2::add_to_linker_sync(&mut linker)?;
    linker.define_unknown_imports_as_traps(&component)?;
    linker.allow_shadowing(true);
    for (interface, item) in component.component_type().imports(&engine) {
        if !interface.starts_with("openidea:plugin/") {
            continue;
        }
        let short = interface
            .strip_prefix("openidea:plugin/")
            .unwrap()
            .split('@')
            .next()
            .unwrap()
            .to_string();
        if let ComponentItem::ComponentInstance(inst) = item.ty {
            for (name, item) in inst.exports(&engine) {
                if matches!(item.ty, ComponentItem::ComponentFunc(_)) {
                    let iface = short.clone();
                    let func = name.to_string();
                    linker.instance(interface)?.func_new(
                        name,
                        move |mut c, _ty, params, results| {
                            let result = host(c.as_context_mut(), &iface, &func, params, results);
                            for param in params {
                                if let Val::Resource(r) = param {
                                    r.resource_drop(&mut c)?;
                                }
                            }
                            result
                        },
                    )?;
                }
            }
        }
    }
    linker.allow_shadowing(false);
    let stderr = MemoryOutputPipe::new(64 << 10);
    let wasi = WasiCtx::builder().stderr(stderr.clone()).build();
    let ai_model = if ai_model::configured(mode) {
        Some(ai_model::Fixture::load(
            mode,
            &output,
            args.get(7).map(String::as_str).unwrap_or(""),
        )?)
    } else {
        None
    };
    let state = State {
        wasi,
        table: ResourceTable::new(),
        limits: TrackedLimits {
            inner: StoreLimitsBuilder::new()
                .memory_size(256 << 20)
                .instances(32)
                .tables(64)
                .memories(8)
                .trap_on_grow_failure(true)
                .build(),
            peak: 0,
            growths: 0,
        },
        root,
        logical_root,
        output,
        files,
        timers: VecDeque::new(),
        storage: if mode == "ai-scope" {
            BTreeMap::from([(
                "code-atlas/global-model/v1".into(),
                serde_json::json!({
                    "mode":"host-agent", "providerId":"fuel-fixture",
                    "endpoint":"", "model":"", "secretName":"atlas-model-key"
                })
                .to_string(),
            )])
        } else {
            ai_model
                .as_ref()
                .map(|fixture| fixture.storage.clone())
                .unwrap_or_default()
        },
        ai_model,
        last_import: String::new(),
        last_remaining: NORMAL,
        active_fuel: NORMAL,
        consumed: 0,
        deadline: Instant::now() + Duration::from_secs(5),
        call_started: Instant::now(),
        peak_segment: 0,
        call_peak_segment: 0,
        next_resource: 10,
        calls: 0,
        messages: 0,
        strict_normal: mode == "ai-scope",
        fake_handoffs: 0,
    };
    let mut store = Store::new(&engine, state);
    store.limiter(|s| &mut s.limits);
    store.set_fuel(NORMAL)?;
    store.set_epoch_deadline(1);
    store.epoch_deadline_callback(|c| {
        if Instant::now() >= c.data().deadline {
            Err(err("isolated host wall-clock deadline exceeded"))
        } else {
            Ok(UpdateDeadline::Continue(1))
        }
    });
    let instance = linker.instantiate(&mut store, &component)?;
    let mut caps = vec![
        "project.read",
        "project.write",
        "editor.read",
        "storage",
        "fs.read",
        "events",
    ];
    if mode == "ai-scope" {
        caps.push("agents");
    }
    if ai_model::configured(mode) {
        caps.extend(["secrets", "net:127.0.0.1"]);
    }
    let context = record(vec![
        ("plugin-id", Val::String("treedeep.atlas".into())),
        ("plugin-version", Val::String("0.1.28".into())),
        ("api-version", Val::String("1.22.0".into())),
        (
            "capabilities",
            Val::List(caps.into_iter().map(|s| Val::String(s.into())).collect()),
        ),
    ]);
    let run = (|| -> Result<()> {
        invoke(&instance, &mut store, "lifecycle", "activate", &[context])?;
        let inv: ResourceAny = Resource::<()>::new_own(1).try_into_resource_any(&mut store)?;
        if ai_model::configured(mode) {
            return ai_model::run(&instance, &mut store, inv, mode, project_id);
        }
        if mode == "ai-scope" {
            run_ai_scope(&instance, &mut store, inv, project_id)?;
            return Ok(());
        }
        if mode == "full" {
            // Use the same bound view requests as the UI, without loading the real project's cache.
            let project_root = ipc(&store.data().logical_root);
            for (kind, payload) in [
                ("ready", serde_json::json!({})),
                (
                    "analyze-project",
                    serde_json::json!({"projectId": project_id, "projectRoot": project_root}),
                ),
            ] {
                let message = serde_json::json!({"requestId": format!("harness-{kind}"), "type": kind, "payload": payload});
                invoke(
                    &instance,
                    &mut store,
                    "view-provider",
                    "handle",
                    &[
                        Val::String("atlas".into()),
                        Val::Variant(
                            "message".into(),
                            Some(Box::new(Val::String(message.to_string()))),
                        ),
                        Val::Resource(inv),
                    ],
                )?;
            }
        } else {
            invoke(
                &instance,
                &mut store,
                "commands",
                "run",
                &[
                    Val::String("analyze-current".into()),
                    Val::Resource(inv),
                    Val::Option(None),
                ],
            )?;
        }
        let source_count = store
            .data()
            .files
            .iter()
            .filter(|path| {
                let name = path
                    .file_name()
                    .and_then(|value| value.to_str())
                    .unwrap_or("");
                if matches!(
                    name,
                    "build.gradle" | "build.gradle.kts" | "settings.gradle" | "settings.gradle.kts"
                ) {
                    return false;
                }
                if name == "Jenkinsfile" {
                    return true;
                }
                matches!(
                    path.extension().and_then(|value| value.to_str()),
                    Some(
                        "rs" | "java"
                            | "kt"
                            | "kts"
                            | "groovy"
                            | "gvy"
                            | "gy"
                            | "gsh"
                            | "gradle"
                            | "ts"
                            | "tsx"
                            | "js"
                            | "jsx"
                            | "mts"
                            | "cts"
                            | "mjs"
                            | "cjs"
                            | "vue"
                            | "html"
                            | "htm"
                            | "css"
                            | "scss"
                            | "sass"
                            | "less"
                            | "styl"
                            | "stylus"
                    )
                )
            })
            .count();
        let max_ticks = if mode == "full" {
            (source_count * 2 + 256).clamp(256, 20_256)
        } else {
            60
        };
        println!("RUN_PLAN timer_limit={max_ticks} source_count={source_count}");
        for tick in 1..=max_ticks {
            let Some(timer) = store.data_mut().timers.pop_front() else {
                println!("NO_PENDING_TIMERS");
                break;
            };
            println!("TIMER_TICK {tick} {timer}");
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
                &instance,
                &mut store,
                "event-handler",
                "handle",
                &[Val::List(vec![event]), Val::Resource(inv)],
            )?;
        }
        Ok(())
    })();
    println!(
        "RUN_SUMMARY peak_segment_fuel={} peak_linear_memory_bytes={} memory_growths={} calls={}",
        store.data().peak_segment,
        store.data().limits.peak,
        store.data().limits.growths,
        store.data().calls
    );
    println!(
        "WASM_STDERR {}",
        String::from_utf8_lossy(&stderr.contents())
    );
    ai_model::write_stats(store.data())?;
    run
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logical_absolute_and_relative_paths_map_to_the_same_fixture_file() {
        let base = std::env::temp_dir();
        let physical = base.join("atlas-owned-fixture");
        let logical = base.join("atlas-logical-project");
        let expected = physical.join("src").join("lib.rs");
        assert_eq!(
            map_fixture_path(&physical, &logical, "src/lib.rs").unwrap(),
            expected
        );
        assert_eq!(
            map_fixture_path(&physical, &logical, &ipc(&logical.join("src/lib.rs"))).unwrap(),
            expected
        );
        assert_ne!(expected, logical.join("src/lib.rs"));
        assert_eq!(
            map_fixture_path(&physical, &logical, ".atlas/cache/graph.json").unwrap(),
            physical.join(".atlas/cache/graph.json")
        );
    }

    #[test]
    fn parent_traversal_and_unrelated_absolute_paths_are_refused() {
        let base = std::env::temp_dir();
        let physical = base.join("atlas-owned-fixture");
        let logical = base.join("atlas-logical-project");
        for raw in [
            "../outside.txt".to_owned(),
            "src/../../outside.txt".to_owned(),
            ipc(&logical.join("../outside.txt")),
            ipc(&base.join("another-project/outside.txt")),
            ipc(&physical.join("src/lib.rs")),
        ] {
            assert!(
                map_fixture_path(&physical, &logical, &raw).is_err(),
                "{raw}"
            );
        }
    }
}
