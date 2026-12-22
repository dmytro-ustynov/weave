//! `ext.mcpCall`: call a tool on another MCP server, over Streamable HTTP or
//! by starting the server as a local program (stdio).

use std::collections::HashMap;
use std::process::Stdio;
use std::time::Duration;

use reqwest::header::{HeaderName, HeaderValue};
use rmcp::ServiceExt;
use rmcp::model::{CallToolRequestParams, ContentBlock};
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use rmcp::transport::{StreamableHttpClientTransport, TokioChildProcess};
use serde_json::{Map, Value, json};

use crate::StepError;

/// Where the server is.
pub enum Server {
    Http {
        url: String,
        /// Sent as `Authorization: Bearer <token>`.
        token: Option<String>,
        headers: Vec<(String, String)>,
    },
    Program {
        command: String,
        args: Vec<String>,
        env: Vec<(String, String)>,
        cwd: std::path::PathBuf,
    },
}

pub enum Op {
    /// Call one tool with these arguments.
    Call {
        tool: String,
        arguments: Map<String, Value>,
    },
    /// List the server's tools.
    List,
}

fn err(e: impl std::fmt::Display) -> StepError {
    StepError::Net(format!("mcp: {e}"))
}

/// The error with its causes, which say what actually went wrong (refused,
/// certificate not trusted, ...).
fn chain(e: &(dyn std::error::Error + 'static)) -> StepError {
    let mut text = e.to_string();
    let mut cause = e.source();
    while let Some(c) = cause {
        let more = c.to_string();
        if !text.contains(&more) {
            text.push_str(": ");
            text.push_str(&more);
        }
        cause = c.source();
    }
    err(text)
}

/// Connect, do `op`, disconnect. A tool's own error comes back as
/// `isError: true` in the result, not as `Err`.
pub async fn run(server: Server, op: Op, timeout: Duration) -> Result<Value, StepError> {
    tokio::time::timeout(timeout, async move {
        let client = match server {
            Server::Http {
                url,
                token,
                headers,
            } => {
                let mut config = StreamableHttpClientTransportConfig::with_uri(url);
                if let Some(t) = token {
                    config = config.auth_header(t);
                }
                let mut custom = HashMap::new();
                for (k, v) in headers {
                    let name = HeaderName::try_from(k.as_str())
                        .map_err(|e| err(format!("header '{k}': {e}")))?;
                    let value = HeaderValue::try_from(v.as_str())
                        .map_err(|e| err(format!("header '{k}': {e}")))?;
                    custom.insert(name, value);
                }
                config.custom_headers = custom;
                ().serve(StreamableHttpClientTransport::from_config(config))
                    .await
                    .map_err(|e| chain(&e))?
            }
            Server::Program {
                command,
                args,
                env,
                cwd,
            } => {
                if !cwd.is_dir() {
                    weave_schema::private_fs::create_dir_all(&cwd).map_err(err)?;
                }
                let mut cmd = tokio::process::Command::new(&command);
                cmd.args(&args)
                    .envs(env.iter().map(|(k, v)| (k, v)))
                    .current_dir(&cwd)
                    .kill_on_drop(true);
                let (transport, _) = TokioChildProcess::builder(cmd)
                    .stderr(Stdio::null())
                    .spawn()
                    .map_err(|e| err(format!("can't start {command}: {e}")))?;
                ().serve(transport).await.map_err(|e| chain(&e))?
            }
        };
        let result = match op {
            Op::List => {
                let tools = client.list_all_tools().await.map_err(|e| chain(&e))?;
                let tools: Vec<Value> = tools
                    .into_iter()
                    .map(|t| {
                        json!({
                            "name": t.name,
                            "description": t.description,
                            "inputSchema": Value::Object((*t.input_schema).clone()),
                        })
                    })
                    .collect();
                json!({ "tools": tools })
            }
            Op::Call { tool, arguments } => {
                let mut params = CallToolRequestParams::new(tool);
                if !arguments.is_empty() {
                    params = params.with_arguments(arguments);
                }
                let r = client.call_tool(params).await.map_err(|e| chain(&e))?;
                result_json(
                    r.is_error.unwrap_or(false),
                    &r.content,
                    r.structured_content,
                )
            }
        };
        let _ = client.cancel().await;
        Ok(result)
    })
    .await
    .map_err(|_| err(format!("no answer within {}s", timeout.as_secs())))?
}

/// `{ isError, text, json, content }`: `text` joins the text parts, `json`
/// is the structured result, or the text parsed as JSON when it is JSON.
fn result_json(is_error: bool, content: &[ContentBlock], structured: Option<Value>) -> Value {
    let text: Vec<&str> = content
        .iter()
        .filter_map(|c| c.as_text().map(|t| t.text.as_str()))
        .collect();
    let text = text.join("\n");
    let parsed = structured.or_else(|| serde_json::from_str::<Value>(&text).ok());
    json!({
        "isError": is_error,
        "text": text,
        "json": parsed,
        "content": serde_json::to_value(content).unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rmcp::model::ContentBlock as Content;

    #[test]
    fn results_expose_text_and_json() {
        let v = result_json(false, &[Content::text("{\"a\":1}")], None);
        assert_eq!(v["json"]["a"], 1);
        assert_eq!(v["text"], "{\"a\":1}");
        let v = result_json(true, &[Content::text("boom")], Some(json!({"x": 2})));
        assert_eq!(
            (v["isError"].clone(), v["json"]["x"].clone()),
            (json!(true), json!(2))
        );
    }
}
