//! MCP over HTTP with API keys: what a remote agent such as Claude Desktop
//! sees. The ignored browser tests require Chrome.

use rmcp::ServiceExt;
use rmcp::model::{
    CallToolRequestParams, GetPromptRequestParams, ReadResourceRequestParams, ResourceContents,
};
use rmcp::transport::StreamableHttpClientTransport;
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use serde_json::{Value, json};
use weave_browser::LaunchOptions;
use weave_server::auth::Scope;
use weave_server::{App, AppConfig};

fn make_app(dir: &std::path::Path) -> App {
    App::new(AppConfig {
        scenarios_dir: dir.join("scenarios"),
        profiles_dir: dir.join("profiles"),
        out_dir: dir.join("out"),
        secrets_path: Some(dir.join("secrets.json")),
        browsers_dir: None,
        ui_state_path: None,
        data_dir: Some(dir.join("data")),
        max_browsers: None,
        allow_exec: false,
        allow_host_files: false,
        settings_path: Some(dir.join("settings.json")),
        schedules_dir: dir.join("schedules"),
        default_launch: LaunchOptions {
            headless: true,
            ..Default::default()
        },
        api_keys_path: Some(dir.join("api-keys.json")),
    })
}

/// Serve the secured router on a free port; returns the MCP URL as seen
/// from "another machine" (a host name other than localhost).
async fn serve(app: App) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let router = weave_server::secured_router(app, None);
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    format!("http://127.0.0.1:{port}/mcp")
}

async fn connect(
    url: &str,
    key: Option<&str>,
) -> Result<rmcp::service::RunningService<rmcp::RoleClient, ()>, String> {
    let mut config = StreamableHttpClientTransportConfig::with_uri(url.to_owned());
    if let Some(k) = key {
        config = config.auth_header(k.to_owned());
    }
    let transport = StreamableHttpClientTransport::from_config(config);
    ().serve(transport).await.map_err(|e| e.to_string())
}

fn obj(v: Value) -> serde_json::Map<String, Value> {
    v.as_object().cloned().unwrap()
}

#[tokio::test]
#[ignore = "requires Chrome"]
async fn snapshots_mask_sensitive_fields() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir(tmp.path().join("data")).unwrap();
    let page = tmp.path().join("data/form.html");
    std::fs::write(
        &page,
        r#"
        <h1>Account</h1>
        <input type="password" placeholder="Password" value="secret-password">
        <input type="hidden" value="secret-hidden">
        <input autocomplete="one-time-code" value="secret-code">
        <input autocomplete="section-pay billing CC-NUMBER" value="secret-card">
        <input autocomplete="current-password" value="secret-current">
        <input autocomplete="new-password" value="secret-new">
        <input value="ordinary">
    "#,
    )
    .unwrap();
    let app = make_app(tmp.path());
    let (_, key) = app
        .keys()
        .create("tester", &[Scope::Read, Scope::Run])
        .unwrap();
    let client = connect(&serve(app).await, Some(&key)).await.unwrap();
    let call = async |name: &'static str, args: Value| {
        client
            .call_tool(CallToolRequestParams::new(name).with_arguments(obj(args)))
            .await
            .unwrap()
            .structured_content
            .unwrap()
    };
    let opened = call(
        "open_session",
        json!({"url": format!("file://{}", page.display())}),
    )
    .await;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let folder = tmp.path().join("out").join(opened["id"].as_str().unwrap());
        assert_eq!(
            folder.metadata().unwrap().permissions().mode() & 0o777,
            0o700
        );
    }
    let session = json!({"sessionId": opened["id"]});
    let snapshot = call("session_snapshot", session.clone()).await;
    // Execute the example clients see in tools/list against the fixture.
    let tools = client.list_all_tools().await.unwrap();
    let tool = tools.iter().find(|t| t.name == "session_step").unwrap();
    let description = tool.description.as_deref().unwrap();
    let example = &description[description.find('{').unwrap()..];
    let mut args = serde_json::Deserializer::from_str(example)
        .into_iter::<Value>()
        .next()
        .unwrap()
        .unwrap();
    args["sessionId"] = opened["id"].clone();
    let extracted = call("session_step", args).await;
    assert_eq!(extracted["ok"], true);
    assert_eq!(extracted["variables"]["heading"], "Account");
    assert!(extracted.get("error").is_none());
    assert!(extracted["snapshot"].is_object());

    let denied = call("session_step", json!({
        "sessionId": opened["id"],
        "step": {"type":"data.readFile", "params":{"path":tmp.path().join("scenarios/private.txt"),"into":"contents"}}
    })).await;
    call("close_session", session).await;
    assert_eq!(denied["ok"], false);
    assert_eq!(denied["variables"]["heading"], "Account");
    assert!(
        denied["error"]
            .as_str()
            .unwrap()
            .contains("outside the allowed folders")
    );

    for result in [&opened["step"]["snapshot"], &snapshot] {
        assert!(!result.to_string().contains("secret-"));
        let fields = result["elements"].as_array().unwrap();
        assert_eq!(fields.len(), 6);
        assert_eq!(fields[0]["text"], "Password");
        for field in &fields[..5] {
            assert_eq!(field["value"], "•••");
            assert_eq!(field["filled"], true);
        }
        assert_eq!(fields[5]["text"], "ordinary");
    }
}

#[tokio::test]
async fn desktop_capabilities_separate_server_features_from_caller_permissions() {
    let tmp = tempfile::tempdir().unwrap();
    let mut cfg = make_app(tmp.path()).config().clone();
    let settings = tmp.path().join("settings.json");
    let extra = tmp.path().join("extra");
    std::fs::create_dir(&extra).unwrap();
    std::fs::write(&settings, json!({"allowedFolders":[extra]}).to_string()).unwrap();
    cfg.settings_path = Some(settings.clone());
    cfg.browsers_dir = Some(tmp.path().join("pinned"));
    cfg.allow_exec = true;
    cfg.allow_host_files = true;
    let app = App::new_desktop(cfg);
    let (_, reader) = app.keys().create("reader", &[Scope::Read]).unwrap();
    let (_, admin) = app.keys().create("admin", &[Scope::Admin]).unwrap();
    let url = serve(app).await;

    for (key, is_admin) in [(&reader, false), (&admin, true)] {
        let client = connect(&url, Some(key)).await.unwrap();
        let response = client
            .call_tool(CallToolRequestParams::new("get_capabilities"))
            .await
            .unwrap();
        let caps = response.structured_content.unwrap();
        assert_eq!(caps["serverMode"], "desktop");
        assert_eq!(
            caps["features"],
            json!({
                "exec":true, "hostFiles":true, "outputs":true, "flowLoop":true,
                "liveProgress":false, "profileManagement":true
            })
        );
        let dirs = &caps["directories"];
        for (name, path) in [
            ("scenarios", "scenarios"),
            ("profiles", "profiles"),
            ("out", "out"),
            ("data", "data"),
            ("schedules", "schedules"),
            ("browsers", "pinned"),
        ] {
            assert_eq!(dirs[name], json!(tmp.path().join(path)));
        }
        if is_admin {
            assert_eq!(
                caps["scopes"],
                json!(["read", "run", "write", "profileAdmin", "admin"])
            );
            assert_eq!(dirs["allowedFolders"], json!([extra]));
            std::fs::write(&settings, r#"{"allowedFolders":[]}"#).unwrap();
            let refreshed = client
                .call_tool(CallToolRequestParams::new("get_capabilities"))
                .await
                .unwrap();
            assert_eq!(
                refreshed.structured_content.unwrap()["directories"]["allowedFolders"],
                json!([])
            );
        } else {
            assert_eq!(caps["scopes"], json!(["read"]));
            assert!(dirs.get("allowedFolders").is_none());
            assert!(!caps.to_string().contains("extra"));
        }
        client.cancel().await.unwrap();
    }
}

#[tokio::test]
async fn readers_can_discover_the_embedded_guide_and_workflow() {
    let tmp = tempfile::tempdir().unwrap();
    let app = make_app(tmp.path());
    let (_, key) = app.keys().create("docs", &[Scope::Read]).unwrap();
    let client = connect(&serve(app).await, Some(&key)).await.unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let resources = client.list_all_resources().await.unwrap();
    let mut expected = Vec::new();
    for entry in std::fs::read_dir(root.join("docs/guide")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|ext| ext == "md") {
            let file = path.file_name().unwrap().to_str().unwrap();
            expected.push((
                format!("weave://docs/guide/{file}"),
                std::fs::read_to_string(path).unwrap(),
            ));
        }
    }
    let skill_uri = "weave://docs/skill";
    let has_skill = root.join("SKILL.md").is_file();
    assert_eq!(
        client.peer_info().unwrap().capabilities.prompts.is_some(),
        has_skill
    );
    let prompts = client.list_all_prompts().await.unwrap();
    let workflow = client
        .get_prompt(GetPromptRequestParams::new("weave-workflow"))
        .await;
    if has_skill {
        let skill = std::fs::read_to_string(root.join("SKILL.md")).unwrap();
        assert!(prompts.iter().any(|prompt| prompt.name == "weave-workflow"));
        let prompt = workflow.unwrap();
        assert_eq!(prompt.messages.len(), 1);
        assert_eq!(prompt.messages[0].role, rmcp::model::Role::User);
        assert_eq!(prompt.messages[0].content.as_text().unwrap().text, skill);
        expected.push((skill_uri.to_owned(), skill));
    } else {
        assert!(prompts.is_empty());
        assert!(workflow.is_err());
        assert!(
            client
                .read_resource(ReadResourceRequestParams::new(skill_uri))
                .await
                .is_err()
        );
    }
    assert_eq!(
        resources
            .iter()
            .filter(|r| r.uri.starts_with("weave://docs/"))
            .count(),
        expected.len()
    );
    for (uri, source) in expected {
        let resource = resources.iter().find(|r| r.uri == uri).unwrap();
        assert_eq!(resource.mime_type.as_deref(), Some("text/markdown"));
        let read = client
            .read_resource(ReadResourceRequestParams::new(uri))
            .await
            .unwrap();
        let ResourceContents::TextResourceContents {
            text, mime_type, ..
        } = &read.contents[0]
        else {
            panic!("Markdown expected");
        };
        assert_eq!(mime_type.as_deref(), Some("text/markdown"));
        assert_eq!(text, &source);
    }
    assert!(
        client
            .get_prompt(GetPromptRequestParams::new("unknown"))
            .await
            .is_err()
    );
    for uri in [
        "weave://docs/guide/../SKILL.md",
        "weave://docs/guide/missing.md",
    ] {
        assert!(
            client
                .read_resource(ReadResourceRequestParams::new(uri))
                .await
                .is_err()
        );
    }
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn remote_agent_with_scoped_keys() {
    let tmp = tempfile::tempdir().unwrap();
    let app = make_app(tmp.path());
    let (_, runner) = app.keys().create("runner", &[Scope::Run]).unwrap();
    let (_, reader) = app.keys().create("reader", &[Scope::Read]).unwrap();
    let (_, builder) = app
        .keys()
        .create("builder", &[Scope::Read, Scope::Write, Scope::Run])
        .unwrap();
    let url = serve(app).await;

    // No key, or a wrong one: refused before MCP starts.
    assert!(connect(&url, None).await.is_err());
    assert!(connect(&url, Some("wv_00000000_nope")).await.is_err());

    // Run permission alone cannot discover workspace folders.
    let client = connect(&url, Some(&runner)).await.unwrap();
    assert!(
        !client
            .list_all_tools()
            .await
            .unwrap()
            .iter()
            .any(|t| t.name == "get_capabilities")
    );
    let denied = client
        .call_tool(CallToolRequestParams::new("get_capabilities"))
        .await
        .unwrap();
    assert_eq!(denied.is_error, Some(true));
    assert!(client.list_all_prompts().await.unwrap().is_empty());
    assert!(
        client
            .get_prompt(GetPromptRequestParams::new("weave-workflow"))
            .await
            .is_err()
    );
    assert!(client.list_all_resources().await.unwrap().is_empty());
    assert!(
        client
            .read_resource(ReadResourceRequestParams::new("weave://docs/skill"))
            .await
            .is_err()
    );
    client.cancel().await.unwrap();

    // A read-only key sees only reading tools.
    let client = connect(&url, Some(&reader)).await.unwrap();
    let peer = client.peer_info().unwrap();
    assert_eq!(
        peer.server_info.as_ref().unwrap().version,
        weave_server::VERSION
    );
    let instructions = peer.instructions.as_deref().unwrap();
    let first = instructions.lines().next().unwrap();
    assert!(first.contains("get_capabilities") && first.contains("web documentation"));
    let caps = client
        .call_tool(CallToolRequestParams::new("get_capabilities"))
        .await
        .unwrap()
        .structured_content
        .unwrap();
    assert_eq!(caps["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(caps["documentationVersion"], caps["version"]);
    assert_eq!(caps["buildCommit"], env!("WEAVE_COMMIT"));
    assert_eq!(caps["schemaVersion"], weave_schema::FORMAT_VERSION);
    assert_eq!(caps["serverMode"], "serve");
    assert_eq!(caps["features"]["exec"], false);
    assert_eq!(caps["features"]["hostFiles"], false);
    let names: Vec<String> = client
        .list_all_tools()
        .await
        .unwrap()
        .into_iter()
        .map(|t| t.name.to_string())
        .collect();
    assert!(names.contains(&"get_capabilities".to_owned()));
    assert!(names.contains(&"list_scenarios".to_owned()), "{names:?}");
    assert!(!names.contains(&"write_scenario".to_owned()), "{names:?}");
    assert!(!names.contains(&"run_scenario".to_owned()), "{names:?}");
    let denied = client
        .call_tool(
            CallToolRequestParams::new("write_scenario")
                .with_arguments(obj(json!({ "name": "x", "scenario": {} }))),
        )
        .await;
    // Refused as a protocol error would be fine too.
    if let Ok(r) = denied {
        assert_eq!(r.is_error, Some(true), "{r:?}");
    }
    client.cancel().await.unwrap();

    // A builder key writes a scenario and reads it back, structured.
    let client = connect(&url, Some(&builder)).await.unwrap();
    let tools = client.list_all_tools().await.unwrap();
    let capabilities = tools.iter().find(|t| t.name == "get_capabilities").unwrap();
    assert!(
        capabilities.output_schema.as_ref().unwrap()["properties"]
            .get("features")
            .is_some()
    );
    let schema = |name: &str| {
        tools
            .iter()
            .find(|t| t.name == name)
            .unwrap()
            .output_schema
            .as_deref()
            .unwrap()
    };
    let open = schema("open_session");
    let step = schema("session_step");
    assert_eq!(open["required"], json!(["id"]));
    assert_eq!(open["properties"]["id"]["type"], "string");
    assert_eq!(open["properties"]["step"], json!(step));
    assert_eq!(step["required"], json!(["ok", "variables", "snapshot"]));
    assert_eq!(step["properties"]["ok"]["type"], "boolean");
    assert_eq!(step["properties"]["error"]["type"], "string");
    for output in [open, step] {
        assert!(output["properties"].get("sessionId").is_none());
    }
    let run_tool = tools.iter().find(|t| t.name == "run_scenario").unwrap();
    assert!(
        run_tool.output_schema.is_some(),
        "tools describe their output"
    );
    assert!(!tools.iter().any(|t| t.name == "set_secret"), "admin only");

    let scenario = json!({
        "formatVersion": 1, "name": "Hello", "start": "a",
        "steps": [{ "id": "a", "type": "flow.end" }]
    });
    let saved = client
        .call_tool(
            CallToolRequestParams::new("write_scenario")
                .with_arguments(obj(json!({ "name": "hello", "scenario": scenario }))),
        )
        .await
        .unwrap();
    assert_ne!(saved.is_error, Some(true), "{saved:?}");
    assert_eq!(saved.structured_content.unwrap()["saved"], "hello");

    let list = client
        .call_tool(CallToolRequestParams::new("list_scenarios"))
        .await
        .unwrap();
    let structured = list.structured_content.expect("structured result");
    assert!(structured.is_object(), "always an object: {structured}");
    assert!(structured.to_string().contains("hello"), "{structured}");

    let bad = client
        .call_tool(
            CallToolRequestParams::new("validate_scenario")
                .with_arguments(obj(json!({ "scenario": { "formatVersion": 1 } }))),
        )
        .await
        .unwrap();
    assert_eq!(bad.structured_content.unwrap()["valid"], false);

    // Resources: the scenario and the schema.
    let resources = client.list_all_resources().await.unwrap();
    let uris: Vec<&str> = resources.iter().map(|r| r.uri.as_str()).collect();
    assert!(uris.contains(&"weave://scenarios/hello"), "{uris:?}");
    let read = client
        .read_resource(ReadResourceRequestParams::new("weave://scenarios/hello"))
        .await
        .unwrap();
    let ResourceContents::TextResourceContents { text, .. } = &read.contents[0] else {
        panic!("text expected");
    };
    assert_eq!(
        serde_json::from_str::<Value>(text).unwrap()["name"],
        "Hello"
    );
    assert!(
        client
            .read_resource(ReadResourceRequestParams::new("weave://nothing/here"))
            .await
            .is_err()
    );
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn open_server_answers_only_this_computer() {
    let tmp = tempfile::tempdir().unwrap();
    let url = serve(make_app(tmp.path())).await;
    // No keys and no token: fine from 127.0.0.1 ...
    let client = connect(&url, None).await.unwrap();
    assert!(!client.list_all_tools().await.unwrap().is_empty());
    client.cancel().await.unwrap();
    // ... but a foreign Host name (DNS rebinding) is refused.
    let res = reqwest::Client::new()
        .get(url.replace("/mcp", "/api/v1/scenarios"))
        .header("host", "evil.example:80")
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 403);
}

/// A browser that does nothing, for scenarios that only call MCP.
struct NoBrowser;

impl weave_browser::BrowserDriver for NoBrowser {
    async fn navigate(&mut self, _: &str) -> weave_browser::Result<()> {
        Ok(())
    }
    async fn back(&mut self) -> weave_browser::Result<()> {
        Ok(())
    }
    async fn reload(&mut self) -> weave_browser::Result<()> {
        Ok(())
    }
    async fn current_url(&mut self) -> weave_browser::Result<String> {
        Ok("about:blank".into())
    }
    async fn click(&mut self, _: &weave_browser::Target) -> weave_browser::Result<()> {
        Ok(())
    }
    async fn type_text(&mut self, _: &weave_browser::Target, _: &str) -> weave_browser::Result<()> {
        Ok(())
    }
    async fn press_key(&mut self, _: &str) -> weave_browser::Result<()> {
        Ok(())
    }
    async fn text(&mut self, _: &weave_browser::Target) -> weave_browser::Result<String> {
        Ok(String::new())
    }
    async fn wait_for(&mut self, _: &weave_browser::Target, _: u64) -> weave_browser::Result<()> {
        Ok(())
    }
    async fn evaluate(&mut self, _: &str) -> weave_browser::Result<Value> {
        Ok(Value::Null)
    }
    async fn screenshot(&mut self, _: &std::path::Path, _: bool) -> weave_browser::Result<()> {
        Ok(())
    }
    async fn save_page(
        &mut self,
        _: weave_browser::SaveFormat,
        _: &std::path::Path,
    ) -> weave_browser::Result<()> {
        Ok(())
    }
    async fn close(self) -> weave_browser::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn scenarios_call_other_mcp_servers() {
    let tmp = tempfile::tempdir().unwrap();
    let app = make_app(tmp.path());
    let (_, key) = app.keys().create("caller", &[Scope::Read]).unwrap();
    let url = serve(app).await;

    let scenario = weave_schema::Scenario::from_json(
        &json!({
            "formatVersion": 1, "name": "t", "start": "list",
            "steps": [
                { "id": "list", "type": "ext.mcpCall", "next": "call",
                  "params": { "url": url, "token": key, "op": "list", "into": "tools" } },
                { "id": "call", "type": "ext.mcpCall", "next": "denied",
                  "params": { "url": url, "token": key, "tool": "validate_scenario",
                              "arguments": { "scenario": { "formatVersion": 1 } } } },
                { "id": "denied", "type": "ext.mcpCall", "next": "end",
                  "params": { "url": url, "token": key, "tool": "delete_scenario",
                              "arguments": { "name": "x" }, "allowFail": true, "into": "denied" } },
                { "id": "end", "type": "flow.end" }
            ]
        })
        .to_string(),
    )
    .unwrap();
    let mut driver = NoBrowser;
    let mut runner = weave_exec::Runner::new(&scenario, &mut driver, Default::default());
    runner.out_dir = tmp.path().join("out");
    let report = runner.run().await;
    assert_eq!(report.status, weave_exec::RunStatus::Ok, "{report:?}");
    let vars = &report.variables;
    let tools = vars["tools"]["tools"].as_array().unwrap();
    assert!(tools.iter().any(|t| t["name"] == "list_runs"));
    assert_eq!(vars["mcp"]["isError"], false);
    assert_eq!(vars["mcp"]["json"]["valid"], false);
    assert_eq!(vars["denied"]["isError"], true, "a read key can't delete");
}

#[cfg(unix)]
#[tokio::test]
#[ignore = "requires Chrome"]
async fn private_run_outputs() {
    use std::os::unix::fs::PermissionsExt;
    use std::time::Duration;
    let tmp = tempfile::tempdir().unwrap();
    let app = make_app(tmp.path());
    let data = tmp.path().join("data");
    std::fs::create_dir(&data).unwrap();
    let shared = data.join("existing.csv");
    std::fs::write(&shared, "header\n").unwrap();
    std::fs::set_permissions(&shared, std::fs::Permissions::from_mode(0o640)).unwrap();
    let run = app.start_run(weave_server::app::RunRequest {
        scenario_json: Some(json!({
            "formatVersion":1, "name":"permissions", "start":"csv",
            "steps":[
                {"id":"csv","type":"ext.script","params":{"script":"csv.write('reports/a.csv', [{id:1}]); fs.copy(inputs.shared, 'copy.csv');"},"next":"append"},
                {"id":"append","type":"data.appendFile","params":{"path":data.join("new.txt"),"text":"new"},"next":"list"},
                {"id":"list","type":"data.list","params":{"path":shared,"op":"add","value":"more"},"next":"cookies"},
                {"id":"cookies","type":"browser.exportCookies","params":{"path":"cookies.json"}}
            ]
        })),
        inputs: std::collections::BTreeMap::from([("shared".into(),json!(shared))]),
        ..Default::default()
    }).unwrap();
    let done = app
        .wait_run(&run.id, Duration::from_secs(60))
        .await
        .unwrap();
    assert!(weave_server::app::run_ok(&done), "{done:?}");
    let job = &done.results[0].out_dir;
    let report = run.out_dir.join("run.json");
    // History and the run summary are persisted after the final state change.
    tokio::time::timeout(Duration::from_secs(10), async {
        while !report.exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    for (path, expected) in [
        (tmp.path().join("out"), 0o700),
        (run.out_dir, 0o700),
        (report, 0o600),
        (job.join("reports"), 0o700),
        (job.join("reports/a.csv"), 0o600),
        (job.join("copy.csv"), 0o600),
        (job.join("cookies.json"), 0o600),
        (data.join("new.txt"), 0o600),
        (shared, 0o640),
    ] {
        assert_eq!(
            path.metadata().unwrap().permissions().mode() & 0o777,
            expected,
            "{}",
            path.display()
        );
    }
}

#[tokio::test]
#[ignore = "requires Chrome"]
async fn profile_conflicts_identify_the_mcp_session_and_rest_debugger() {
    let tmp = tempfile::tempdir().unwrap();
    let app = make_app(tmp.path());
    // Avoid prompting to unlock a desktop keyring during this lock test.
    let mode = if cfg!(windows) {
        "private"
    } else {
        "shareable"
    };
    app.create_profile(
        serde_json::from_value(json!({"id":"shop", "storage":{"mode":mode}})).unwrap(),
    )
    .unwrap();
    let path = tmp.path().join("profiles/shop/.lock");
    let (info, key) = app
        .keys()
        .create("tester", &[Scope::Read, Scope::Run])
        .unwrap();
    let url = serve(app).await;
    let api = format!("{}/api/v1", url.strip_suffix("/mcp").unwrap());
    let client = connect(&url, Some(&key)).await.unwrap();
    let call = async |name: &'static str, args: Value| {
        client
            .call_tool(CallToolRequestParams::new(name).with_arguments(obj(args)))
            .await
            .unwrap()
            .structured_content
            .unwrap()
    };
    let http = reqwest::Client::new();
    let session = call("open_session", json!({"profile":"shop"})).await;
    let record = std::fs::read_to_string(&path).unwrap();
    assert!(!record.contains(&info.id) && !record.contains(&key));
    let owner: Value = serde_json::from_str(&record).unwrap();
    assert_eq!(owner["process"], "server");
    assert_eq!(owner["holder"], "session");
    assert_eq!(owner["id"], session["id"]);
    assert_eq!(owner["client"], "MCP");
    let response = http
        .post(format!("{api}/sessions"))
        .bearer_auth(&key)
        .json(&json!({"profile":"shop"}))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), reqwest::StatusCode::CONFLICT);
    let message = response.text().await.unwrap();
    assert!(
        message.contains(session["id"].as_str().unwrap()) && message.contains("by MCP"),
        "{message}"
    );
    call("close_session", json!({"sessionId":session["id"]})).await;
    assert!(!path.exists());

    let debug: Value = http
        .post(format!("{api}/debug"))
        .bearer_auth(&key)
        .json(&json!({"profile":"shop","headed":false,"scenarioJson":{
            "formatVersion":1,"name":"Orders","start":"a","steps":[{"id":"a","type":"flow.end"}]
        }}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let owner: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(owner["holder"], "debug");
    assert_eq!(owner["id"], debug["id"]);
    assert_eq!(owner["scenario"], "Orders");
    assert_eq!(owner["client"], "REST");
    let conflict = call("open_session", json!({"profile":"shop"})).await;
    let message = conflict["error"].as_str().unwrap();
    assert!(
        message.contains("debug session")
            && message.contains("Orders")
            && message.contains("by REST"),
        "{message}"
    );
    call("close_session", json!({"sessionId":debug["id"]})).await;
    assert!(!path.exists());
}

#[tokio::test]
async fn step_help_matches_the_catalogue_and_needs_read_access() {
    let tmp = tempfile::tempdir().unwrap();
    let app = make_app(tmp.path());
    let (_, reader) = app.keys().create("reader", &[Scope::Read]).unwrap();
    let (_, runner) = app.keys().create("runner", &[Scope::Run]).unwrap();
    let url = serve(app).await;
    let help = |kind: &str| {
        CallToolRequestParams::new("get_step_help").with_arguments(obj(json!({"type":kind})))
    };
    let client = connect(&url, Some(&runner)).await.unwrap();
    assert_eq!(
        client
            .call_tool(help("page.evaluate"))
            .await
            .unwrap()
            .is_error,
        Some(true)
    );
    client.cancel().await.unwrap();

    let client = connect(&url, Some(&reader)).await.unwrap();
    let tools = client.list_all_tools().await.unwrap();
    let tool = tools.iter().find(|t| t.name == "get_step_help").unwrap();
    assert_eq!(tool.input_schema["required"], json!(["type"]));
    assert!(tool.output_schema.is_some());
    let list = client
        .call_tool(CallToolRequestParams::new("list_step_types"))
        .await
        .unwrap()
        .structured_content
        .unwrap();
    let read = client
        .read_resource(ReadResourceRequestParams::new("weave://steps"))
        .await
        .unwrap();
    let ResourceContents::TextResourceContents { text, .. } = &read.contents[0] else {
        panic!("expected JSON text")
    };
    let resource: Vec<Value> = serde_json::from_str(text).unwrap();
    let entries = list["stepTypes"].as_array().unwrap();
    assert_eq!(entries.len(), weave_schema::steps::CATALOGUE.len());
    assert_eq!(entries.len(), resource.len());
    for (entry, detailed) in entries.iter().zip(&resource) {
        let description = entry["description"].as_str().unwrap();
        assert!(!description.is_empty() && !description.contains('\n'));
        for field in [
            "type",
            "summary",
            "params",
            "requiredParams",
            "branches",
            "terminal",
        ] {
            assert_eq!(entry[field], detailed[field]);
        }
        assert_eq!(detailed["example"]["type"], entry["type"]);
        for param in detailed["example"]["params"].as_object().unwrap().keys() {
            assert!(
                detailed["parameters"][param]["type"].is_string(),
                "{}: {param}",
                entry["type"]
            );
        }
        for name in entry["requiredParams"].as_array().unwrap() {
            assert_eq!(
                detailed["parameters"][name.as_str().unwrap()]["required"],
                true
            );
        }
    }
    let page = client
        .call_tool(help("page.evaluate"))
        .await
        .unwrap()
        .structured_content
        .unwrap();
    assert_eq!(page["executionContext"], "browser");
    assert_eq!(page["parameters"]["script"]["type"], "string");
    assert_eq!(page["parameters"]["into"]["required"], false);
    assert_eq!(page["timeout"]["configurable"], false);
    let entry = resource
        .iter()
        .find(|d| d["type"] == "page.evaluate")
        .unwrap();
    for (key, value) in page.as_object().unwrap() {
        assert_eq!(value, &entry[key]);
    }
    let unknown = client.call_tool(help("page.unknown")).await.unwrap();
    assert_eq!(unknown.is_error, Some(true));
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn profile_updates_never_grant_mcp_security_edits() {
    let tmp = tempfile::tempdir().unwrap();
    let app = make_app(tmp.path());
    app.create_profile(serde_json::from_value(json!({"id":"shop"})).unwrap())
        .unwrap();
    let (_, admin) = app.keys().create("admin", &[Scope::Admin]).unwrap();
    let (_, writer) = app.keys().create("writer", &[Scope::Write]).unwrap();
    let url = serve(app).await;
    for key in [admin, writer] {
        let client = connect(&url, Some(&key)).await.unwrap();
        let edit = async |patch: Value| {
            client
                .call_tool(
                    CallToolRequestParams::new("update_profile")
                        .with_arguments(obj(json!({"id":"shop","patch":patch}))),
                )
                .await
                .unwrap()
        };
        assert_eq!(
            edit(json!({"siteIsolation":false})).await.is_error,
            Some(true)
        );
        let saved = edit(json!({"tags":["ok"]}))
            .await
            .structured_content
            .unwrap();
        assert_eq!(saved["tags"], json!(["ok"]));
        assert_eq!(saved["siteIsolation"], true);
    }
}

#[tokio::test]
#[ignore = "requires Chrome and a desktop for the manual sign-in window"]
async fn login_closes_before_headless_checks_and_persists_results() {
    let tmp = tempfile::tempdir().unwrap();
    let site = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", site.local_addr().unwrap());
    let router = axum::Router::new()
        .route(
            "/login",
            axum::routing::get(|| async {
                ([("set-cookie", "demo=ok; Max-Age=3600; Path=/")], "Welcome")
            }),
        )
        .route(
            "/account",
            axum::routing::get(|headers: axum::http::HeaderMap| async move {
                let authenticated = headers.get("cookie").is_some_and(|v| v == "demo=ok");
                axum::response::Html(if authenticated {
                    "<button>My account</button>"
                } else {
                    "Please sign in"
                })
            }),
        );
    tokio::spawn(async move { axum::serve(site, router).await.unwrap() });
    let app = make_app(tmp.path());
    let mode = if cfg!(windows) {
        "private"
    } else {
        "shareable"
    };
    let mut checks = json!({
        "account":{"url":format!("{base}/account"),"target":{"role":"button","name":"My account"}},
        "missing":{"url":format!("{base}/account"),"target":"#not-there"}
    });
    app.create_profile(
        serde_json::from_value(json!({
            "id":"demo","storage":{"mode":mode},"signInChecks":checks
        }))
        .unwrap(),
    )
    .unwrap();
    let (_, key) = app.keys().create("run", &[Scope::Run]).unwrap();
    let client = connect(&serve(app.clone()).await, Some(&key))
        .await
        .unwrap();
    let call = async |name: &'static str, args: Value| {
        let reply = client
            .call_tool(CallToolRequestParams::new(name).with_arguments(obj(args)))
            .await
            .unwrap();
        assert_ne!(reply.is_error, Some(true), "{reply:?}");
        reply.structured_content.unwrap()
    };
    let login = call("open_profile_for_login", json!({"id":"demo"})).await;
    let id = &login["id"];
    assert!(app.check_profile_signin("demo", None).await.is_err());
    app.session_step(
        id.as_str().unwrap(),
        json!({"type":"browser.navigate","params":{"url":format!("{base}/login")}}),
    )
    .await
    .unwrap();
    let closed = call("close_session", json!({"sessionId":id})).await;
    assert_eq!(closed["checks"]["account"]["signedIn"], true, "{closed}");
    assert_eq!(closed["checks"]["missing"]["signedIn"], false);
    let manual = call(
        "check_profile_signin",
        json!({"id":"demo","name":"account"}),
    )
    .await;
    assert_eq!(manual["account"]["signedIn"], true);
    assert!(manual.get("missing").is_none());
    let restarted = make_app(tmp.path());
    let saved = restarted.sign_in_results("demo").unwrap();
    assert_eq!(saved.len(), 2);
    assert_eq!(
        json!(saved)["account"]["checkedAt"],
        manual["account"]["checkedAt"]
    );
    let file =
        std::fs::read_to_string(tmp.path().join("profiles/demo/sign-in-results.json")).unwrap();
    assert!(!file.contains(&base) && !file.contains("My account") && !file.contains("demo=ok"));
    checks["account"]["target"] = json!("button");
    restarted
        .update_profile("demo", json!({"signInChecks":checks}), Default::default())
        .unwrap();
    let saved = restarted.sign_in_results("demo").unwrap();
    assert!(!saved.contains_key("account") && saved.contains_key("missing"));
}

#[tokio::test]
async fn readers_can_inspect_idle_profiles_over_rest_and_mcp() {
    let tmp = tempfile::tempdir().unwrap();
    let app = make_app(tmp.path());
    app.create_profile(serde_json::from_value(json!({
        "id":"shop", "variables":{"hidden":"private-value"},
        "signInChecks":{"account":{"url":"https://login.example.org/private","target":"#secret-selector"}}
    })).unwrap()).unwrap();
    let (_, key) = app.keys().create("reader", &[Scope::Read]).unwrap();
    let url = serve(app.clone()).await;
    let inspect = format!(
        "{}/api/v1/profiles/shop/inspect",
        url.strip_suffix("/mcp").unwrap()
    );
    let request = || reqwest::Client::new().get(&inspect).bearer_auth(&key);
    let lock = weave_profiles::ProfileStore::new(tmp.path().join("profiles"))
        .lock("shop")
        .unwrap();
    assert_eq!(
        request().send().await.unwrap().status(),
        reqwest::StatusCode::CONFLICT
    );
    drop(lock);
    let rest: Value = request()
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let client = connect(&url, Some(&key)).await.unwrap();
    let reply = client
        .call_tool(
            CallToolRequestParams::new("inspect_profile").with_arguments(obj(json!({"id":"shop"}))),
        )
        .await
        .unwrap();
    assert_eq!(reply.structured_content.unwrap(), rest);
    assert_eq!(
        rest["sites"]["example.org"]["checks"],
        json!({"account":null})
    );
    assert!(rest["warnings"].as_array().unwrap().is_empty());
    assert!(!rest.to_string().contains("private"));
    assert!(!rest.to_string().contains("secret-selector"));
}

#[tokio::test]
async fn retention_scope_does_not_grant_general_mcp_edits() {
    let tmp = tempfile::tempdir().unwrap();
    let app = make_app(tmp.path());
    app.create_profile(
        serde_json::from_value(json!({"id":"shop","variables":{"test":"private-marker"}})).unwrap(),
    )
    .unwrap();
    let (_, keeper) = app.keys().create("keeper", &[Scope::ProfileAdmin]).unwrap();
    let (_, writer) = app.keys().create("writer", &[Scope::Write]).unwrap();
    let url = serve(app).await;
    for (key, protected) in [(keeper, true), (writer, false)] {
        let client = connect(&url, Some(&key)).await.unwrap();
        let tools = client.list_all_tools().await.unwrap();
        assert!(tools.iter().any(|t| t.name == "update_profile"));
        let call = async |name: &'static str, args: Value| {
            client
                .call_tool(CallToolRequestParams::new(name).with_arguments(obj(args)))
                .await
                .unwrap()
        };
        let edit =
            async |patch: Value| call("update_profile", json!({"id":"shop","patch":patch})).await;
        let response = edit(
            json!({"data":{"keepSites":if protected {json!(["shop.example.org"])}else{json!([])}}}),
        )
        .await;
        assert_eq!(response.is_error == Some(true), !protected);
        if protected {
            assert!(
                !response
                    .structured_content
                    .unwrap()
                    .to_string()
                    .contains("private-marker")
            );
        }
        assert_eq!(
            edit(json!({"data":{"afterRun":{"cache":"clear"}}}))
                .await
                .is_error
                == Some(true),
            protected
        );
        assert_eq!(
            edit(json!({"tags":["updated"]})).await.is_error == Some(true),
            protected
        );
        assert_eq!(
            call(
                "create_profile",
                json!({"profile":{"id":"other","data":{"afterRun":{"storage":"clear"}}}})
            )
            .await
            .is_error,
            Some(true)
        );
    }
}

#[tokio::test]
async fn cleanup_requires_category_scopes_and_explicit_confirmation() {
    let tmp = tempfile::tempdir().unwrap();
    let app = make_app(tmp.path());
    app.create_profile(serde_json::from_value(json!({"id":"sample"})).unwrap())
        .unwrap();
    let root = tmp.path().join("profiles/sample/user-data/Default");
    std::fs::create_dir_all(root.join("Cache")).unwrap();
    let cache = root.join("Cache/fixture");
    std::fs::write(&cache, "sample").unwrap();
    let (_, writer) = app.keys().create("writer", &[Scope::Write]).unwrap();
    let (_, keeper) = app.keys().create("keeper", &[Scope::ProfileAdmin]).unwrap();
    let (_, reader) = app.keys().create("reader", &[Scope::Read]).unwrap();
    let (_, both) = app
        .keys()
        .create("both", &[Scope::ProfileAdmin, Scope::Write])
        .unwrap();
    let url = serve(app).await;
    let api = format!(
        "{}/api/v1/profiles/sample/clean",
        url.strip_suffix("/mcp").unwrap()
    );
    let post = async |key: &str, spec: Value| {
        reqwest::Client::new()
            .post(&api)
            .bearer_auth(key)
            .json(&spec)
            .send()
            .await
            .unwrap()
    };
    let request = json!({"categories":["cache"]});
    assert_eq!(post(&reader, request.clone()).await.status(), 403);
    assert_eq!(post(&keeper, request.clone()).await.status(), 403);
    for category in ["logins", "autofill", "permissions", "cookies", "storage"] {
        let spec = json!({"categories":[category]});
        assert_eq!(post(&writer, spec.clone()).await.status(), 403);
        assert_eq!(post(&keeper, spec).await.status(), 200);
    }
    let override_request = json!({"categories":["cache"],"overrideKeepSites":true,"confirm":true});
    assert_eq!(post(&writer, override_request.clone()).await.status(), 403);
    assert_eq!(post(&both, override_request).await.status(), 400);
    let preview: Value = post(&writer, request.clone()).await.json().await.unwrap();
    assert_eq!(preview["preview"], true);
    assert!(preview["previewToken"].is_string());
    for token in [Value::Null, json!("stale")] {
        assert_eq!(
            post(
                &writer,
                json!({"categories":["cache"],"confirm":true,"previewToken":token})
            )
            .await
            .status(),
            400
        );
    }
    assert!(cache.exists());
    for (key, ok) in [(&keeper, false), (&writer, true)] {
        let client = connect(&url, Some(key)).await.unwrap();
        let clean = async |spec: Value| {
            client
                .call_tool(
                    CallToolRequestParams::new("clean_profile")
                        .with_arguments(obj(json!({"id":"sample","spec":spec}))),
                )
                .await
                .unwrap()
        };
        let sensitive = clean(json!({"categories":["cookies"]})).await;
        assert_eq!(sensitive.is_error == Some(true), ok);
        let response = clean(
            json!({"categories":["cache"],"confirm":true,"previewToken":preview["previewToken"]}),
        )
        .await;
        assert_eq!(response.is_error == Some(true), !ok);
        assert_eq!(cache.exists(), !ok);
    }
}

#[tokio::test]
#[ignore = "requires Chrome"]
async fn selective_cleanup_preserves_protected_origin_in_chrome() {
    use weave_browser::{BrowserDriver, ChromeDriver};
    let tmp = tempfile::tempdir().unwrap();
    let store = weave_profiles::ProfileStore::new(tmp.path());
    let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = server.local_addr().unwrap().port();
    let router = axum::Router::new().route("/", axum::routing::get(|| async { "Test" }));
    tokio::spawn(async move { axum::serve(server, router).await.unwrap() });
    let mode = if cfg!(windows) {
        "private"
    } else {
        "shareable"
    };
    let profile = store
        .create(
            &serde_json::from_value(json!({
                "id":"sample","storage":{"mode":mode},"data":{"keepSites":["localhost"]}
            }))
            .unwrap(),
        )
        .unwrap();
    let launch = async || {
        ChromeDriver::launch(store.launch_options(&profile).unwrap())
            .await
            .unwrap()
    };
    let mut browser = launch().await;
    for host in ["localhost", "127.0.0.1"] {
        browser
            .navigate(&format!("http://{host}:{port}/"))
            .await
            .unwrap();
        browser.evaluate("localStorage.setItem('demo','fixture'); document.cookie='demo=fixture; Max-Age=3600; Path=/'; true").await.unwrap();
    }
    browser.close().await.unwrap();
    let mut spec: weave_schema::profile::CleanSpec =
        serde_json::from_value(json!({"categories":["cookies","storage","cache"]})).unwrap();
    let preview = store
        .clean(
            "sample",
            spec.clone(),
            Default::default(),
            Default::default(),
        )
        .await
        .unwrap();
    spec.confirm = true;
    spec.preview_token = preview.preview_token;
    let report = json!(
        store
            .clean("sample", spec, Default::default(), Default::default())
            .await
            .unwrap()
    );
    assert_eq!(report["skipped"], json!(["cache"]), "{report}");
    assert!(!report.to_string().contains("fixture"));
    let mut browser = launch().await;
    for (host, keep) in [("localhost", true), ("127.0.0.1", false)] {
        browser
            .navigate(&format!("http://{host}:{port}/"))
            .await
            .unwrap();
        assert_eq!(
            browser
                .evaluate("localStorage.getItem('demo') !== null")
                .await
                .unwrap(),
            keep,
            "{host}"
        );
        assert_eq!(
            browser
                .evaluate("document.cookie.includes('demo=')")
                .await
                .unwrap(),
            keep,
            "{host}"
        );
    }
    browser.close().await.unwrap();
}
