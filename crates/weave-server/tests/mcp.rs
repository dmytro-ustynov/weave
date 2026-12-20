//! MCP over HTTP with API keys: what a remote agent such as Claude Desktop
//! sees. Needs no browser.

use rmcp::ServiceExt;
use rmcp::model::{CallToolRequestParams, ReadResourceRequestParams, ResourceContents};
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
        schedules_dir: dir.join("schedules"),
        default_launch: LaunchOptions::default(),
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
async fn remote_agent_with_scoped_keys() {
    let tmp = tempfile::tempdir().unwrap();
    let app = make_app(tmp.path());
    let (_, reader) = app.keys().create("reader", &[Scope::Read]).unwrap();
    let (_, builder) = app
        .keys()
        .create("builder", &[Scope::Read, Scope::Write, Scope::Run])
        .unwrap();
    let url = serve(app).await;

    // No key, or a wrong one: refused before MCP starts.
    assert!(connect(&url, None).await.is_err());
    assert!(connect(&url, Some("wv_00000000_nope")).await.is_err());

    // A read-only key sees only reading tools.
    let client = connect(&url, Some(&reader)).await.unwrap();
    let names: Vec<String> = client
        .list_all_tools()
        .await
        .unwrap()
        .into_iter()
        .map(|t| t.name.to_string())
        .collect();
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
