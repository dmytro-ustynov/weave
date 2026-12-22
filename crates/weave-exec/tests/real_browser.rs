//! End-to-end run in a real Chrome. Needs Chrome installed, so it is ignored
//! by default: `cargo test -p weave-exec -- --ignored`.

use std::collections::BTreeMap;

use serde_json::json;
use weave_browser::{BrowserDriver, ChromeDriver, LaunchOptions};
use weave_exec::{RunStatus, Runner};
use weave_schema::Scenario;

#[tokio::test]
#[ignore = "needs a local Chrome"]
async fn local_form_in_chrome() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let text = std::fs::read_to_string(root.join("local-form.scenario.json")).unwrap();
    let scenario = Scenario::from_json(&text).unwrap();
    let url = format!(
        "file://{}",
        root.join("site/form.html")
            .canonicalize()
            .unwrap()
            .display()
    );
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("out");

    let mut driver = ChromeDriver::launch(LaunchOptions {
        headless: true,
        ..Default::default()
    })
    .await
    .unwrap();
    let mut runner = Runner::new(
        &scenario,
        &mut driver,
        BTreeMap::from([("url".into(), json!(url))]),
    );
    runner.out_dir = out.clone();
    runner.env.scenario_dir = Some(root);
    let report = runner.run().await;
    driver.close().await.unwrap();

    assert_eq!(report.status, RunStatus::Ok, "{report:#?}");
    assert_eq!(report.variables["title"], json!("Weave test form"));
    for f in ["form.png", "form.mhtml", "form.pdf"] {
        let meta = out.join(f).metadata().unwrap();
        assert!(meta.len() > 0, "{f} missing");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(meta.permissions().mode() & 0o777, 0o600, "{f}");
        }
    }
}
