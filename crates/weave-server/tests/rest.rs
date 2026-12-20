//! REST API checks that need no browser.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;
use weave_browser::LaunchOptions;
use weave_server::{App, AppConfig};

fn app(dir: &std::path::Path) -> axum::Router {
    weave_server::router(make_app(dir))
}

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

async fn call(
    router: &axum::Router,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut req = Request::builder().method(method).uri(uri);
    let body = match body {
        Some(v) => {
            req = req.header("content-type", "application/json");
            Body::from(v.to_string())
        }
        None => Body::empty(),
    };
    let res = router
        .clone()
        .oneshot(req.body(body).unwrap())
        .await
        .unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

fn scenario() -> Value {
    json!({
        "formatVersion": 1, "name": "Demo", "start": "a",
        "steps": [{ "id": "a", "type": "flow.end" }]
    })
}

#[tokio::test]
async fn scenario_crud_and_validation() {
    let tmp = tempfile::tempdir().unwrap();
    let r = app(tmp.path());

    let (s, body) = call(&r, "GET", "/api/v1/scenarios", None).await;
    assert_eq!((s, body), (StatusCode::OK, json!([])));

    let (s, _) = call(&r, "PUT", "/api/v1/scenarios/demo", Some(scenario())).await;
    assert_eq!(s, StatusCode::OK);
    assert!(tmp.path().join("scenarios/demo.scenario.json").is_file());

    let (s, body) = call(&r, "GET", "/api/v1/scenarios/demo", None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(body["name"], "Demo");

    let (_, list) = call(&r, "GET", "/api/v1/scenarios", None).await;
    assert_eq!(list[0]["name"], "demo");

    let bad = json!({ "formatVersion": 1, "name": "x", "start": "nope", "steps": [] });
    let (s, body) = call(&r, "PUT", "/api/v1/scenarios/bad", Some(bad.clone())).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        body["issues"][0]["message"]
            .as_str()
            .unwrap()
            .contains("nope")
    );

    let (s, body) = call(&r, "POST", "/api/v1/validate", Some(bad)).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(body["valid"], false);

    let (s, _) = call(&r, "GET", "/api/v1/scenarios/..%2Fetc", None).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);

    let (s, _) = call(&r, "DELETE", "/api/v1/scenarios/demo", None).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    let (s, _) = call(&r, "GET", "/api/v1/scenarios/demo", None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn profiles_and_run_errors() {
    let tmp = tempfile::tempdir().unwrap();
    let r = app(tmp.path());

    let (s, _) = call(
        &r,
        "POST",
        "/api/v1/profiles",
        Some(json!({ "id": "p1", "tags": ["x"] })),
    )
    .await;
    assert_eq!(s, StatusCode::CREATED);
    let (s, _) = call(&r, "POST", "/api/v1/profiles", Some(json!({ "id": "p1" }))).await;
    assert_eq!(s, StatusCode::CONFLICT);
    let (_, list) = call(&r, "GET", "/api/v1/profiles", None).await;
    assert_eq!(list[0]["id"], "p1");

    let (s, _) = call(
        &r,
        "POST",
        "/api/v1/runs",
        Some(json!({ "scenario": "missing" })),
    )
    .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, _) = call(&r, "POST", "/api/v1/runs", Some(json!({}))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, _) = call(
        &r,
        "POST",
        "/api/v1/runs",
        Some(json!({ "scenarioJson": scenario(), "profiles": ["ghost"] })),
    )
    .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, _) = call(&r, "GET", "/api/v1/schema/scenario", None).await;
    assert_eq!(s, StatusCode::OK);
}

async fn call_as(
    router: &axum::Router,
    method: &str,
    path: &str,
    key: &str,
    body: Option<Value>,
) -> StatusCode {
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("authorization", format!("Bearer {key}"))
        .header("content-type", "application/json")
        .body(Body::from(body.map(|b| b.to_string()).unwrap_or_default()))
        .unwrap();
    router.clone().oneshot(req).await.unwrap().status()
}

#[tokio::test]
async fn api_keys_reach_only_their_scopes() {
    use weave_server::auth::Scope;
    let tmp = tempfile::tempdir().unwrap();
    let app = make_app(tmp.path());
    let r = weave_server::secured_router(app.clone(), None);
    // No keys and no token: open, as before.
    assert_eq!(
        call(&r, "GET", "/api/v1/scenarios", None).await.0,
        StatusCode::OK
    );
    let (_, reader) = app.keys().create("reader", &[Scope::Read]).unwrap();
    let (_, admin) = app.keys().create("admin", &[Scope::Admin]).unwrap();
    // A key exists now, so calls need one.
    assert_eq!(
        call(&r, "GET", "/api/v1/scenarios", None).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        call(&r, "GET", "/api/v1/health", None).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        call_as(&r, "GET", "/api/v1/scenarios", &reader, None).await,
        StatusCode::OK
    );
    let sc = json!({"formatVersion": 1, "name": "x", "start": "e", "steps": [{"id": "e", "type": "flow.end"}]});
    assert_eq!(
        call_as(&r, "PUT", "/api/v1/scenarios/x", &reader, Some(sc.clone())).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call_as(&r, "PUT", "/api/v1/scenarios/x", &admin, Some(sc)).await,
        StatusCode::OK
    );
    assert_eq!(
        call_as(&r, "GET", "/api/v1/keys", &reader, None).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call_as(&r, "GET", "/api/v1/keys", &admin, None).await,
        StatusCode::OK
    );
    // ?key= works where headers can't be sent.
    let req = Request::get(format!("/api/v1/scenarios?key={reader}"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        r.clone().oneshot(req).await.unwrap().status(),
        StatusCode::OK
    );
}

#[tokio::test]
async fn token_is_enforced() {
    let tmp = tempfile::tempdir().unwrap();
    let r = weave_server::secured_router(make_app(tmp.path()), Some("s3cret".into()));
    let (s, _) = call(&r, "GET", "/api/v1/health", None).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let req = Request::get("/api/v1/health")
        .header("authorization", "Bearer s3cret")
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        r.clone().oneshot(req).await.unwrap().status(),
        StatusCode::OK
    );
}

#[tokio::test]
async fn scenarios_in_folders_and_schedules() {
    let tmp = tempfile::tempdir().unwrap();
    let r = app(tmp.path());

    let (s, _) = call(&r, "PUT", "/api/v1/scenarios/shop/login", Some(scenario())).await;
    assert_eq!(s, StatusCode::OK);
    assert!(
        tmp.path()
            .join("scenarios/shop/login.scenario.json")
            .is_file()
    );
    // Encoded slashes work the same way.
    let (s, body) = call(&r, "GET", "/api/v1/scenarios/shop%2Flogin", None).await;
    assert_eq!((s, body["name"].clone()), (StatusCode::OK, json!("Demo")));
    let (_, list) = call(&r, "GET", "/api/v1/scenarios", None).await;
    assert_eq!(list[0]["name"], "shop/login");
    for bad in ["shop/../x", "/abs", "a//b", "shop/.hidden"] {
        let uri = format!("/api/v1/scenarios/{}", bad.replace('/', "%2F"));
        let (s, _) = call(&r, "PUT", &uri, Some(scenario())).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{bad}");
    }

    let sched = json!({ "everyMinutes": 30, "run": { "scenario": "shop/login" } });
    let (s, body) = call(&r, "PUT", "/api/v1/schedules/half-hourly", Some(sched)).await;
    assert_eq!(s, StatusCode::OK, "{body}");
    assert_eq!(body["nextRuns"].as_array().unwrap().len(), 3);
    let (_, list) = call(&r, "GET", "/api/v1/schedules", None).await;
    assert_eq!(list[0]["schedule"]["run"]["scenario"], "shop/login");
    let missing = json!({ "cron": "0 9 * * *", "run": { "scenario": "nope" } });
    let (s, _) = call(&r, "PUT", "/api/v1/schedules/x", Some(missing)).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, _) = call(&r, "DELETE", "/api/v1/schedules/half-hourly", None).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
}

fn dir_data(tmp: &tempfile::TempDir) -> std::path::PathBuf {
    let d = tmp.path().join("data");
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[tokio::test]
async fn files_import_and_ui_state() {
    let tmp = tempfile::tempdir().unwrap();
    let r = app(tmp.path());

    let put = |uri: &str, body: &str| {
        Request::builder()
            .method("PUT")
            .uri(uri)
            .body(Body::from(body.to_string()))
            .unwrap()
    };
    let send = |req: Request<Body>| async { r.clone().oneshot(req).await.unwrap().status() };

    let s = send(put(
        "/api/v1/files/pack/a.scenario.json",
        &scenario().to_string(),
    ))
    .await;
    assert_eq!(s, StatusCode::CREATED);
    assert_eq!(
        send(put("/api/v1/files/pack/a.scenario.json", "{}")).await,
        StatusCode::CONFLICT
    );
    assert_eq!(
        send(put(
            "/api/v1/files/pack/a.scenario.json?overwrite=true",
            &scenario().to_string()
        ))
        .await,
        StatusCode::CREATED
    );
    assert_eq!(
        send(put("/api/v1/files/pack/lib/x.js", "1")).await,
        StatusCode::CREATED
    );
    assert_eq!(
        send(put("/api/v1/files/pack/run.sh", "x")).await,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        send(put("/api/v1/files/pack/%2E%2E/%2E%2E/x.json", "x")).await,
        StatusCode::BAD_REQUEST
    );
    let (_, list) = call(&r, "GET", "/api/v1/scenarios", None).await;
    assert_eq!(list[0]["name"], "pack/a");

    // Browsing: listing, reading, the data folder, read-only run output.
    let (s, list) = call(&r, "GET", "/api/v1/files?root=scenarios&dir=pack", None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(list[0]["name"], "lib");
    assert_eq!(list[0]["dir"], true);
    assert_eq!(list[1]["path"], "pack/a.scenario.json");
    let (s, body) = call(&r, "GET", "/api/v1/files/pack/a.scenario.json", None).await;
    assert_eq!((s, body["name"].clone()), (StatusCode::OK, json!("Demo")));
    assert_eq!(
        send(put("/api/v1/files/news/out.csv?root=data", "a,b\n1,2\n")).await,
        StatusCode::CREATED
    );
    let (_, list) = call(&r, "GET", "/api/v1/files?root=data&dir=news", None).await;
    assert_eq!(list[0]["size"], 8);
    assert_eq!(
        send(put("/api/v1/files/x.csv?root=out", "a")).await,
        StatusCode::BAD_REQUEST
    );
    let (s, _) = call(
        &r,
        "GET",
        "/api/v1/files/..%2F..%2Fsecrets.json?root=data",
        None,
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, _) = call(&r, "GET", "/api/v1/files/pack/missing.js", None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);

    // The scenario overview finds scripts next to the scenario and outputs.
    let with_script = json!({
        "formatVersion": 1, "name": "With script", "start": "a",
        "inputs": { "out": { "type": "string", "default": dir_data(&tmp).join("res.csv") } },
        "outputs": ["{{inputs.out}}"],
        "steps": [
            { "id": "a", "type": "ext.script", "params": { "file": "lib/x.js" }, "next": "b" },
            { "id": "b", "type": "ext.script", "params": { "file": "gone.js" }, "next": "c" },
            { "id": "c", "type": "flow.end" }
        ]
    });
    assert_eq!(
        send(put(
            "/api/v1/files/pack/b.scenario.json",
            &with_script.to_string()
        ))
        .await,
        StatusCode::CREATED
    );
    std::fs::write(dir_data(&tmp).join("res.csv"), "a,b\n1,\"x\ny\"\n3,4\n").unwrap();
    let (s, o) = call(&r, "GET", "/api/v1/overview/pack/b", None).await;
    assert_eq!(s, StatusCode::OK, "{o}");
    assert_eq!(o["folder"], "pack");
    assert_eq!(o["scripts"][0]["path"], "pack/lib/x.js");
    assert_eq!(o["scripts"][0]["shared"], false);
    assert_eq!(o["scripts"][1]["exists"], false);
    assert_eq!(o["outputs"][0]["root"], "data");
    assert_eq!(o["outputs"][0]["rel"], "res.csv");
    assert_eq!(o["outputs"][0]["rows"], 2);
    assert_eq!(o["files"][0]["path"], "pack/lib", "{o}");

    // Without a state file the UI state is null.
    let (s, state) = call(&r, "GET", "/api/v1/app/state", None).await;
    assert_eq!((s, state), (StatusCode::OK, Value::Null));
    let (_, info) = call(&r, "GET", "/api/v1/app/info", None).await;
    assert_eq!(info["desktop"], false);
    let (s, _) = call(&r, "POST", "/api/v1/app/quit", None).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
}
