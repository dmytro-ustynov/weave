//! `captcha.solve`: hand a captcha to a solving service and put the answer
//! into the page.
//!
//! 2captcha, Anti-Captcha and CapSolver share one JSON protocol
//! (`POST /createTask`, then `POST /getTaskResult` until ready), so one
//! client covers all three, and any compatible service via a base URL.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::StepError;

pub fn service_url(service: &str) -> String {
    match service {
        "" | "2captcha" => "https://api.2captcha.com".into(),
        "anti-captcha" | "anticaptcha" => "https://api.anti-captcha.com".into(),
        "capsolver" => "https://api.capsolver.com".into(),
        url => url.trim_end_matches('/').to_owned(),
    }
}

/// The task object for a captcha kind. CapSolver spells some types its own way.
pub fn task(
    kind: &str,
    capsolver: bool,
    page_url: &str,
    site_key: Option<&str>,
    image_b64: Option<&str>,
    action: Option<&str>,
) -> Result<Value, StepError> {
    let need_key = || {
        site_key
            .map(str::to_owned)
            .ok_or_else(|| StepError::Params("no site key found on the page; set 'siteKey'".into()))
    };
    Ok(match kind {
        "recaptchaV2" => json!({
            "type": if capsolver { "ReCaptchaV2TaskProxyLess" } else { "RecaptchaV2TaskProxyless" },
            "websiteURL": page_url, "websiteKey": need_key()?,
        }),
        "recaptchaV3" => json!({
            "type": if capsolver { "ReCaptchaV3TaskProxyLess" } else { "RecaptchaV3TaskProxyless" },
            "websiteURL": page_url, "websiteKey": need_key()?,
            "pageAction": action.unwrap_or("verify"), "minScore": 0.7,
        }),
        "hcaptcha" => json!({
            "type": "HCaptchaTaskProxyless", "websiteURL": page_url, "websiteKey": need_key()?,
        }),
        "turnstile" => json!({
            "type": if capsolver { "AntiTurnstileTaskProxyLess" } else { "TurnstileTaskProxyless" },
            "websiteURL": page_url, "websiteKey": need_key()?,
        }),
        "image" => json!({
            "type": "ImageToTextTask",
            "body": image_b64.ok_or_else(|| StepError::Params("image captcha needs 'target'".into()))?,
        }),
        other => {
            return Err(StepError::Params(format!(
                "unknown captcha kind '{other}' (recaptchaV2, recaptchaV3, hcaptcha, turnstile, image)"
            )));
        }
    })
}

/// The answer inside a ready solution.
fn answer(solution: &Value) -> Option<String> {
    ["gRecaptchaResponse", "token", "text"]
        .iter()
        .find_map(|k| solution.get(*k).and_then(Value::as_str))
        .map(str::to_owned)
}

/// Create the task and poll until the service answers.
pub async fn solve(
    base: &str,
    api_key: &str,
    task: Value,
    poll: Duration,
    timeout: Duration,
) -> Result<String, StepError> {
    let net = |e: &dyn std::fmt::Display| StepError::Net(format!("captcha service: {e}"));
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| net(&e))?;
    let call = |path: &str, body: Value| {
        let req = client.post(format!("{base}{path}")).json(&body);
        async move {
            let v: Value = req
                .send()
                .await
                .map_err(|e| net(&e))?
                .json()
                .await
                .map_err(|e| net(&e))?;
            if v["errorId"].as_i64().unwrap_or(0) != 0 {
                let code = v["errorCode"].as_str().unwrap_or("error");
                let desc = v["errorDescription"].as_str().unwrap_or("");
                return Err(StepError::Net(format!("captcha service: {code} {desc}")));
            }
            Ok(v)
        }
    };
    let created = call("/createTask", json!({ "clientKey": api_key, "task": task })).await?;
    // Some services answer synchronously (e.g. CapSolver image tasks).
    if created["status"] == "ready"
        && let Some(a) = answer(&created["solution"])
    {
        return Ok(a);
    }
    let id = created["taskId"].clone();
    if id.is_null() {
        return Err(StepError::Net("captcha service returned no taskId".into()));
    }
    let deadline = Instant::now() + timeout;
    loop {
        tokio::time::sleep(poll).await;
        let r = call(
            "/getTaskResult",
            json!({ "clientKey": api_key, "taskId": id }),
        )
        .await?;
        if r["status"] == "ready" {
            return answer(&r["solution"]).ok_or_else(|| {
                StepError::Net(format!(
                    "captcha solution without a token: {}",
                    r["solution"]
                ))
            });
        }
        if Instant::now() >= deadline {
            return Err(StepError::Net(format!(
                "captcha not solved within {} s",
                timeout.as_secs()
            )));
        }
    }
}

/// Finds the widget's site key and callback on the page.
pub const DETECT_JS: &str = r#"(() => {
  const el = document.querySelector('[data-sitekey]');
  let key = el && el.getAttribute('data-sitekey');
  if (!key) {
    for (const f of document.querySelectorAll('iframe[src]')) {
      const u = new URL(f.src, location.href);
      key = u.searchParams.get('k') || u.searchParams.get('sitekey');
      if (key) break;
    }
  }
  return { siteKey: key || null, callback: el && el.getAttribute('data-callback') || null, url: location.href };
})()"#;

/// Puts a token where the widget would and calls the page's callback.
pub fn inject_js(kind: &str, token: &str) -> String {
    let field = match kind {
        "hcaptcha" => "[name=\"h-captcha-response\"], [name=\"g-recaptcha-response\"]",
        "turnstile" => "[name=\"cf-turnstile-response\"]",
        _ => "[name=\"g-recaptcha-response\"]",
    };
    format!(
        r#"(() => {{
  const token = {token};
  const fields = document.querySelectorAll({field});
  fields.forEach((f) => {{ f.value = token; f.innerHTML = token; f.dispatchEvent(new Event('input', {{ bubbles: true }})); }});
  const el = document.querySelector('[data-sitekey]');
  const name = el && el.getAttribute('data-callback');
  let called = false;
  if (name) {{
    const fn = name.split('.').reduce((o, k) => (o ? o[k] : undefined), window);
    if (typeof fn === 'function') {{ fn(token); called = true; }}
  }}
  return {{ fields: fields.length, callback: called }};
}})()"#,
        token = Value::String(token.to_owned()),
        field = Value::String(field.to_owned()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_tasks_for_each_service() {
        let t = task(
            "recaptchaV2",
            false,
            "https://x.test",
            Some("k1"),
            None,
            None,
        )
        .unwrap();
        assert_eq!(t["type"], "RecaptchaV2TaskProxyless");
        let t = task("turnstile", true, "https://x.test", Some("k1"), None, None).unwrap();
        assert_eq!(t["type"], "AntiTurnstileTaskProxyLess");
        assert!(task("hcaptcha", false, "u", None, None, None).is_err());
        assert!(task("image", false, "u", None, Some("aGk="), None).is_ok());
        assert_eq!(service_url("capsolver"), "https://api.capsolver.com");
        assert_eq!(service_url("http://localhost:9/"), "http://localhost:9");
        assert_eq!(answer(&json!({"text": "abc"})).as_deref(), Some("abc"));
    }
}
