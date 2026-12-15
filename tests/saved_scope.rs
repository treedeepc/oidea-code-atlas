use openidea_plugin::views::{ViewEvent, Views};
use openidea_plugin::{Event, Plugin, mock::MockHost};
use openidea_plugin_treedeep_atlas::Main;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(1);

// 通过公开消息桥保存视图，再重建插件实例，覆盖真实缓存恢复和重新分析链路。
fn message(plugin: &mut Main, host: &MockHost, kind: &str, mut payload: Value) -> Value {
    if kind != "ready" {
        let binding = host
            .view_messages()
            .iter()
            .rev()
            .filter_map(|(_, raw)| {
                let value: Value = serde_json::from_str(raw).ok()?;
                let data = value.get("data")?;
                Some((
                    data.get("projectId")?.as_str()?.to_string(),
                    data.get("graph")?.get("snapshotId")?.as_str()?.to_string(),
                ))
            })
            .next()
            .expect("项目和图快照上下文");
        payload["projectId"] = json!(binding.0);
        payload["expectedSnapshotId"] = json!(binding.1);
    }
    let request_id = format!("saved-scope-{}", NEXT.fetch_add(1, Ordering::Relaxed));
    plugin
        .handle(
            "atlas",
            ViewEvent::Message(
                json!({"requestId": request_id, "type": kind, "payload": payload}).to_string(),
            ),
            &host.invocation(),
        )
        .unwrap();
    let reply = host
        .view_messages()
        .iter()
        .rev()
        .filter_map(|(_, raw)| serde_json::from_str::<Value>(raw).ok())
        .find(|value| value["requestId"] == request_id)
        .expect("消息响应");
    assert_eq!(reply["ok"], true, "{kind}: {reply}");
    reply["data"].clone()
}

#[test]
fn saved_scope_survives_reload_without_automatically_resuming_source_analysis() {
    for (target, filters) in [
        ("/project/z_group/src/lib.rs", vec!["scope:file-relations"]),
        (
            "/project/z_group/src",
            vec![
                "scope:path-relations",
                "scope-kind:directory",
                "scope-path:z_group%2Fsrc",
            ],
        ),
        (
            "/project/z_group/Cargo.toml",
            vec![
                "scope:path-relations",
                "scope-kind:package",
                "scope-path:z_group",
            ],
        ),
    ] {
        let host = MockHost::install().with_capabilities(&[
            "project.read",
            "project.write",
            "editor.read",
            "events",
            "vcs.read",
            "storage",
        ]);
        host.add_file(
            "Cargo.toml",
            "[package]\nname=\"scope-root\"\nversion=\"0.1.0\"\nedition=\"2024\"\n",
        );
        host.add_file("src/lib.rs", "pub fn root() {}\n");
        host.add_file(
            "a_noise.rs",
            &(0..100)
                .map(|i| format!("pub fn noise_{i}() {{}}\n"))
                .collect::<String>(),
        );
        host.add_dir("z_group");
        host.add_dir("z_group/src");
        host.add_file(
            "z_group/Cargo.toml",
            "[package]\nname=\"scope-detail\"\nversion=\"0.1.0\"\nedition=\"2024\"\n",
        );
        host.add_file(
            "z_group/src/lib.rs",
            "pub fn center() { helper(); }\nfn helper() {}\n",
        );
        let mut plugin = Main::default();
        plugin.activate(&host.context("treedeep.atlas")).unwrap();
        let initial = message(&mut plugin, &host, "ready", json!({}));
        let mut config = initial["workspace"]["config"].clone();
        config["analysis"]["maxNodes"] = json!(40);
        message(
            &mut plugin,
            &host,
            "save-config",
            json!({"config":config,"expectedRevision":initial["workspace"]["revision"]}),
        );
        host.select_paths(&[target]);
        plugin
            .run_command("analyze-current", &host.invocation(), None)
            .unwrap();
        let mut focused = message(&mut plugin, &host, "ready", json!({}));
        for _ in 0..8 {
            if focused["analysisTask"]["status"] != "running" {
                break;
            }
            let timer = openidea_plugin_treedeep_atlas::model::stable_id(
                "atlas-batch",
                focused["analysisTask"]["id"].as_str().unwrap(),
            );
            plugin.handle_events(&[Event::Timer(timer)], &host.invocation());
            focused = message(&mut plugin, &host, "ready", json!({}));
        }
        assert_ne!(focused["analysisTask"]["status"], "running", "{target}");
        let center = focused["pendingFileFocus"]["nodeId"].clone();
        assert!(center.is_string(), "{target}");
        let mut view = focused["workspace"]["view"].clone();
        view["focusedNode"] = center.clone();
        view["selectedNode"] = center;
        view["filters"] = json!(filters);
        message(
            &mut plugin,
            &host,
            "save-view",
            json!({"view":view,"expectedRevision":focused["workspace"]["revision"]}),
        );
        let saved_view = view.clone();
        plugin.deactivate();
        let mut restored = Main::default();
        restored.activate(&host.context("treedeep.atlas")).unwrap();
        message(&mut restored, &host, "ready", json!({}));
        restored
            .run_command("refresh", &host.invocation(), None)
            .unwrap();
        let refreshed = message(&mut restored, &host, "ready", json!({}));
        assert_eq!(refreshed["workspace"]["view"], saved_view, "{target}");
        assert_ne!(refreshed["analysisTask"]["status"], "running", "{target}");
        let nodes = refreshed["graph"]["nodes"].as_array().unwrap();
        assert!(
            nodes
                .iter()
                .any(|node| node["pendingSource"]["path"] == "z_group/src/lib.rs"),
            "saved scope source remains in the real catalog: {target}"
        );
        assert!(
            !nodes.iter().any(|node| node["source"].is_object()),
            "reloading or refreshing a saved view must not parse sources: {target}"
        );
        assert!(
            !refreshed["graph"]["edges"]
                .as_array()
                .unwrap()
                .iter()
                .any(|edge| edge["kind"] == "calls"),
            "catalog cannot claim unparsed calls: {target}"
        );
        assert!(host.requests().is_empty());
        assert!(host.process_runs().is_empty());
        restored.deactivate();
    }
}
