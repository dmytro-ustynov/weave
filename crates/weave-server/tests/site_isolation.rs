//! Exercise real out-of-process frames using two sites on one loopback server.
use axum::{Router, response::Html, routing::get};
use serde_json::json;
use weave_browser::{BrowserDriver, ChromeDriver, LaunchOptions, Target};

#[tokio::test]
#[ignore = "requires Chrome"]
async fn isolated_frames_explain_the_profile_setting() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let router = Router::new()
        .route(
            "/",
            get(move || async move {
                Html(format!(
                    r#"<iframe id="same" src="/inner"></iframe>
                <iframe id="cross" src="http://localhost:{port}/inner"></iframe>"#
                ))
            }),
        )
        .route("/inner", get(|| async { Html("<p>inside</p>") }));
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let target = |frame: &str| Target::from_json(&json!({"frame":frame,"css":"p"})).unwrap();
    for site_isolation in [true, false] {
        let mut driver = ChromeDriver::launch(LaunchOptions {
            headless: true,
            site_isolation,
            ..Default::default()
        })
        .await
        .unwrap();
        driver
            .navigate(&format!("http://127.0.0.1:{port}/"))
            .await
            .unwrap();
        let same = driver.text(&target("#same")).await;
        let cross = driver.text(&target("#cross")).await;
        driver.close().await.unwrap();
        assert_eq!(same.unwrap(), "inside");
        if site_isolation {
            let error = cross.unwrap_err().to_string();
            assert!(error.contains("siteIsolation"), "{error}");
        } else {
            assert_eq!(cross.unwrap(), "inside");
        }
    }
}
