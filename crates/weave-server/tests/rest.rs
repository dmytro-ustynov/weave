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
        allow_host_files: false,
        settings_path: Some(dir.join("settings.json")),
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
async fn version_and_build_match_the_server() {
    let tmp = tempfile::tempdir().unwrap();
    let r = app(tmp.path());
    for route in ["/api/v1/health", "/api/v1/app/info"] {
        let (status, body) = call(&r, "GET", route, None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(body["build"], weave_server::BUILD);
    }
    assert!(!weave_server::BUILD.is_empty());
    assert_eq!(
        weave_server::VERSION,
        format!("{}+{}", env!("CARGO_PKG_VERSION"), weave_server::BUILD)
    );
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
    assert_eq!(list[0]["siteIsolation"], true);
    let (_, modes) = call(&r, "GET", "/api/v1/profile-storage", None).await;
    assert_eq!(modes["os"], std::env::consts::OS);
    assert_eq!(
        list[0]["storage"]["mode"],
        if modes["private"] == true {
            "private"
        } else {
            "shareable"
        }
    );
    let (s, edited) = call(
        &r,
        "PUT",
        "/api/v1/profiles/p1/site-isolation",
        Some(json!({"siteIsolation": false})),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(edited["siteIsolation"], false);
    assert_eq!(edited["storage"], list[0]["storage"]);
    let (s, _) = call(
        &r,
        "PUT",
        "/api/v1/profiles/p1/site-isolation",
        Some(json!({"siteIsolation": true, "storage": {"mode":"shareable"}})),
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);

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

#[tokio::test]
async fn settings_are_shared_and_do_not_grant_the_scenarios_root() {
    let tmp = tempfile::tempdir().unwrap();
    let other = make_app(tmp.path());
    let router = app(tmp.path());
    let out = tmp.path().join("out/session");
    let shared = tmp.path().join("shared");
    std::fs::create_dir(&shared).unwrap();
    let check = |p: &std::path::Path| other.run_env().resolve_file(&out, p.to_str().unwrap());
    assert!(check(&tmp.path().join("scenarios/file.js")).is_err());
    assert!(check(&tmp.path().join("data/file.csv")).is_ok());
    assert!(check(&shared).is_err());
    let uri = "/api/v1/app/settings";
    let grants = json!({"allowedFolders":[shared,shared]});
    assert_eq!(
        call(&router, "PUT", uri, Some(grants)).await.0,
        StatusCode::NO_CONTENT
    );
    assert!(check(&shared).is_ok());
    let bad = json!({"allowedFolders":["relative"]});
    assert_eq!(
        call(&router, "PUT", uri, Some(bad)).await.0,
        StatusCode::BAD_REQUEST
    );
    let (_, saved) = call(&router, "GET", uri, None).await;
    assert_eq!(
        saved["allowedFolders"],
        json!([shared.canonicalize().unwrap()])
    );
    assert_eq!(saved["allowHostFiles"], false);
    let empty = json!({"allowedFolders":[]});
    assert_eq!(
        call(&router, "PUT", uri, Some(empty)).await.0,
        StatusCode::NO_CONTENT
    );
    assert!(check(&shared).is_err());
}

#[cfg(unix)]
#[test]
fn new_files_cannot_escape_through_directory_links() {
    let tmp = tempfile::tempdir().unwrap();
    let app = make_app(tmp.path());
    for folder in ["scenarios", "data"] {
        let dir = tmp.path().join(folder);
        std::fs::create_dir_all(&dir).unwrap();
        std::os::unix::fs::symlink(tmp.path(), dir.join("link")).unwrap();
    }
    for root in [
        weave_server::FileRoot::Data,
        weave_server::FileRoot::Scenarios,
    ] {
        assert!(app.write_file(root, "link/new.csv", b"x", true).is_err());
    }
    assert!(!tmp.path().join("new.csv").exists());
}

#[tokio::test]
async fn step_help_preserves_the_rest_list_and_reports_execution_details() {
    let tmp = tempfile::tempdir().unwrap();
    let r = app(tmp.path());
    let (_, list) = call(&r, "GET", "/api/v1/steps", None).await;
    assert_eq!(list, weave_schema::steps::catalogue_json());
    let (status, local) = call(&r, "GET", "/api/v1/steps/ext.script", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(local["executionContext"], "weave");
    assert_eq!(local["timeout"]["defaultMs"], 60_000);
    assert!(local["result"].as_str().unwrap().contains("scriptResult"));
    let (_, extract) = call(&r, "GET", "/api/v1/steps/page.extract", None).await;
    assert_eq!(extract["parameters"]["into"]["required"], true);
    assert_eq!(extract["parameters"]["wait"]["type"], "boolean");
    assert_eq!(extract["timeout"]["defaultMs"], weave_exec::ELEMENT_WAIT_MS);
    let (status, _) = call(&r, "GET", "/api/v1/steps/unknown", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn edits_require_write_and_protected_fields_require_admin() {
    use weave_server::auth::Scope;
    let tmp = tempfile::tempdir().unwrap();
    let app = make_app(tmp.path());
    let old = app
        .create_profile(
            serde_json::from_value(json!({"id":"test","fingerprint":{"noiseSeed":u64::MAX}}))
                .unwrap(),
        )
        .unwrap();
    let (_, writer) = app.keys().create("writer", &[Scope::Write]).unwrap();
    let (_, admin) = app.keys().create("admin", &[Scope::Admin]).unwrap();
    let (_, reader) = app.keys().create("reader", &[Scope::Read]).unwrap();
    let r = weave_server::secured_router(app.clone(), None);
    let path = "/api/v1/profiles/test";
    for patch in [
        json!({"siteIsolation":false}),
        json!({"storage":null}),
        json!({"browser":{"executable":"other"}}),
    ] {
        assert_eq!(
            call_as(&r, "PATCH", path, &writer, Some(patch)).await,
            StatusCode::FORBIDDEN
        );
    }
    assert_eq!(app.get_profile("test").unwrap(), old);
    let patch = json!({"tags":["test"],"browser":{"headless":false}});
    assert_eq!(
        call_as(&r, "PATCH", path, &reader, Some(patch.clone())).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call_as(&r, "PATCH", path, &writer, Some(patch)).await,
        StatusCode::OK
    );
    assert_eq!(
        call_as(
            &r,
            "PATCH",
            path,
            &admin,
            Some(json!({"siteIsolation":false}))
        )
        .await,
        StatusCode::OK
    );
    let new = app.get_profile("test").unwrap();
    assert_eq!(new.tags, ["test"]);
    assert!(!new.browser.headless);
    assert_eq!(new.site_isolation, Some(false));
    assert_eq!(new.fingerprint, old.fingerprint);
}

#[tokio::test]
async fn sign_in_checks_validate_targets_and_require_run() {
    use weave_server::auth::Scope;
    let tmp = tempfile::tempdir().unwrap();
    let app = make_app(tmp.path());
    let r = weave_server::secured_router(app.clone(), None);
    let (_, reader) = app.keys().create("read", &[Scope::Read]).unwrap();
    let (_, writer) = app.keys().create("write", &[Scope::Write]).unwrap();
    let (_, runner) = app.keys().create("run", &[Scope::Run]).unwrap();
    app.create_profile(serde_json::from_value(json!({"id":"sample"})).unwrap())
        .unwrap();
    for (url, target) in [
        ("file:///tmp/example", json!("button")),
        ("https://example.com", json!({})),
        ("https://a:b@example.com", json!("button")),
    ] {
        assert_eq!(
            call_as(
                &r,
                "PATCH",
                "/api/v1/profiles/sample",
                &writer,
                Some(json!({"signInChecks":{"test":{"url":url,"target":target}}}))
            )
            .await,
            StatusCode::BAD_REQUEST
        );
    }
    let checks = "/api/v1/profiles/sample/check-signin";
    for key in [&reader, &writer] {
        for path in [checks, "/api/v1/profiles/sample/signin"] {
            assert_eq!(
                call_as(&r, "POST", path, key, None).await,
                StatusCode::FORBIDDEN
            );
        }
    }
    assert_eq!(
        call_as(&r, "GET", checks, &reader, None).await,
        StatusCode::OK
    );
    assert_eq!(
        call_as(&r, "POST", checks, &runner, Some(json!({}))).await,
        StatusCode::OK
    );
    assert_eq!(
        call_as(&r, "POST", checks, &runner, Some(json!({"name":"unknown"}))).await,
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn retention_merges_by_category_and_enforces_both_scopes() {
    use weave_server::auth::Scope;
    let tmp = tempfile::tempdir().unwrap();
    let app = make_app(tmp.path());
    let r = weave_server::secured_router(app.clone(), None);
    let (_, writer) = app.keys().create("writer", &[Scope::Write]).unwrap();
    let (_, keeper) = app.keys().create("keeper", &[Scope::ProfileAdmin]).unwrap();
    let (_, admin) = app.keys().create("admin", &[Scope::Admin]).unwrap();
    let path = "/api/v1/profiles/sample";
    let protected = json!({"keepSites":["Accounts.Example.org.","accounts.example.org"],"afterRun":{"cookies":"clear","storage":"clear"}});
    let create = json!({"id":"sample","data":protected});
    assert_eq!(
        call_as(
            &r,
            "POST",
            "/api/v1/profiles",
            &writer,
            Some(create.clone())
        )
        .await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call_as(&r, "POST", "/api/v1/profiles", &admin, Some(create)).await,
        StatusCode::CREATED
    );
    let patch =
        async |key: &str, changes: Value| call_as(&r, "PATCH", path, key, Some(changes)).await;
    for changes in [
        json!({"data":null}),
        json!({"data":{"afterRun":null}}),
        json!({"data":{"keepSites":[]}}),
        json!({"data":{"afterRun":{"storage":"keep","cache":"clear"}}}),
    ] {
        assert_eq!(patch(&writer, changes).await, StatusCode::FORBIDDEN);
    }
    assert_eq!(
        patch(&keeper, json!({"data":{"afterRun":{"history":"clear"}}})).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        patch(&keeper, json!({"tags":["bad"]})).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        patch(&keeper, json!({"data":{"afterRun":{"cookies":"keep"}}})).await,
        StatusCode::OK
    );
    assert_eq!(
        patch(
            &writer,
            json!({"data":{"afterRun":{"cache":"clear","history":"clear"}}})
        )
        .await,
        StatusCode::OK
    );
    let saved = json!(app.get_profile("sample").unwrap());
    assert_eq!(
        saved["data"],
        json!({"keepSites":["accounts.example.org"],"afterRun":{
        "cookies":"keep","storage":"clear","history":"clear","cache":"clear"}})
    );
    assert_eq!(
        patch(&writer, json!({"data":{"afterRun":{"cache":"delete"}}})).await,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        patch(&admin, json!({"data":{"afterRun":{"logins":"clear"}}})).await,
        StatusCode::BAD_REQUEST
    );
    for host in [
        "",
        "https://example.org",
        "example.org/path",
        "*.example.org",
        "example.org:443",
        "a..org",
    ] {
        assert_eq!(
            patch(&keeper, json!({"data":{"keepSites":[host]}})).await,
            StatusCode::BAD_REQUEST
        );
    }
    assert_eq!(json!(app.get_profile("sample").unwrap()), saved);
    assert_eq!(patch(&admin, json!({"data":null})).await, StatusCode::OK);
    assert!(
        json!(app.get_profile("sample").unwrap())
            .get("data")
            .is_none()
    );
}

#[tokio::test]
async fn debugger_drafts_require_an_existing_saved_context() {
    let tmp = tempfile::tempdir().unwrap();
    let router = app(tmp.path());
    for name in ["missing", "../outside"] {
        let body = json!({"scenario":name, "scenarioJson":scenario()});
        let (status, _) = call(&router, "POST", "/api/v1/debug", Some(body)).await;
        assert_eq!(
            status,
            if name == "missing" {
                StatusCode::NOT_FOUND
            } else {
                StatusCode::BAD_REQUEST
            }
        );
    }
}

#[tokio::test]
#[ignore = "requires Chrome"]
async fn debugger_runs_edited_graph_with_saved_script_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let app = make_app(tmp.path());
    app.put_scenario("shop/demo", scenario()).unwrap();
    app.put_scenario_file("shop/helper.js", b"return {marker: 42}", false)
        .unwrap();
    let mut draft = scenario();
    draft["steps"] = json!([
        {"id":"a","type":"ext.script","params":{"file":"helper.js"},"next":"end"},
        {"id":"end","type":"flow.end"}
    ]);
    let view = app
        .debug_start(weave_server::app::DebugRequest {
            scenario: Some("shop/demo".into()),
            scenario_json: Some(draft),
            headed: Some(false),
            ..Default::default()
        })
        .await
        .unwrap();
    let result = app.debug_continue(&view.id, Default::default()).await;
    app.close_session(&view.id).await.unwrap();
    let result = result.unwrap();
    assert_eq!(
        result.variables.get("marker"),
        Some(&json!(42)),
        "{:?}",
        result.message
    );
}
