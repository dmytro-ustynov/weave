//! The OpenAPI 3.1 description of the REST API, served at
//! `/api/v1/openapi.json`, so tools can generate clients and people can
//! browse it in Swagger UI or similar.

use axum::http::Method;
use schemars::JsonSchema;
use serde_json::{Map, Value, json};

use crate::auth::rest_scope;

/// (method, path, summary, request body schema, response schema)
type Op = (
    &'static str,
    &'static str,
    &'static str,
    Option<&'static str>,
    &'static str,
);

const OPS: &[Op] = &[
    (
        "get",
        "/health",
        "Is Weave up; its version.",
        None,
        "Object",
    ),
    (
        "get",
        "/app/settings",
        "File grants and host access for this instance.",
        None,
        "Object",
    ),
    (
        "put",
        "/app/settings",
        "Replace this user's shared folder grants.",
        Some("Settings"),
        "Object",
    ),
    ("get", "/openapi.json", "This document.", None, "Object"),
    (
        "get",
        "/schema/{kind}",
        "JSON Schema of a scenario or a profile (kind: scenario, profile).",
        None,
        "Object",
    ),
    (
        "get",
        "/steps",
        "Every step type with its parameters, help and branches.",
        None,
        "Array",
    ),
    (
        "get",
        "/steps/{type}",
        "Detailed step help and an example.",
        None,
        "StepHelp",
    ),
    ("get", "/scenarios", "Saved scenarios.", None, "Array"),
    (
        "get",
        "/scenarios/{name}",
        "One scenario. Names may contain folders (shop/login).",
        None,
        "Scenario",
    ),
    (
        "put",
        "/scenarios/{name}",
        "Save a scenario; answers with warnings.",
        Some("Scenario"),
        "Object",
    ),
    (
        "delete",
        "/scenarios/{name}",
        "Delete a scenario.",
        None,
        "Object",
    ),
    (
        "post",
        "/validate",
        "Check a scenario without saving it.",
        Some("Scenario"),
        "Object",
    ),
    (
        "get",
        "/overview/{name}",
        "A scenario's inputs, variables and the steps that set them.",
        None,
        "Object",
    ),
    (
        "get",
        "/runs",
        "Runs, newest first (query: scenario, limit).",
        None,
        "Array",
    ),
    (
        "post",
        "/runs",
        "Start a run: one job, a job per row, or one per profile.",
        Some("RunRequest"),
        "Run",
    ),
    (
        "get",
        "/runs/{id}",
        "A run's state and results.",
        None,
        "Run",
    ),
    (
        "patch",
        "/runs/{id}",
        "Change a running run's priority or browsers.",
        Some("RunUpdate"),
        "Run",
    ),
    ("post", "/runs/{id}/cancel", "Cancel a run.", None, "Run"),
    (
        "post",
        "/runs/{id}/pause",
        "Pause a run: no new jobs start.",
        None,
        "Run",
    ),
    (
        "post",
        "/runs/{id}/resume",
        "Resume a paused run.",
        None,
        "Run",
    ),
    (
        "post",
        "/runs/{id}/stop",
        "Finish running jobs, start no more.",
        None,
        "Run",
    ),
    (
        "get",
        "/runs/{id}/previews",
        "Which jobs have a live picture.",
        None,
        "Object",
    ),
    (
        "get",
        "/runs/{id}/jobs/{job}/preview",
        "A job's latest page picture (JPEG).",
        None,
        "Binary",
    ),
    (
        "get",
        "/system",
        "Load, browsers in use and the browser limit.",
        None,
        "Object",
    ),
    (
        "put",
        "/system",
        "Change the browser limit.",
        Some("Object"),
        "Object",
    ),
    (
        "get",
        "/events",
        "Live run events (Server-Sent Events).",
        None,
        "EventStream",
    ),
    ("get", "/profiles", "Browser profiles.", None, "Array"),
    (
        "post",
        "/profiles",
        "Create a profile.",
        Some("Profile"),
        "Profile",
    ),
    (
        "get",
        "/profile-storage",
        "Available login storage modes.",
        None,
        "Object",
    ),
    (
        "put",
        "/profiles/{id}/site-isolation",
        "Set site isolation on an idle profile.",
        Some("SiteIsolation"),
        "Profile",
    ),
    (
        "patch",
        "/profiles/{id}",
        "Edit idle profile settings. Use confirmFingerprint=true or confirmStorage=true in the query to acknowledge changes.",
        Some("Object"),
        "Profile",
    ),
    (
        "post",
        "/profiles/{id}/clean",
        "Preview manual cleanup. Repeat the same request with confirm=true and the returned previewToken to execute. Cache and history require write. Other categories and overrides require profileAdmin.",
        Some("CleanSpec"),
        "Object",
    ),
    (
        "post",
        "/profiles/{id}/signin",
        "Open a visible login session. DELETE /sessions/{id} closes it and returns all check results.",
        None,
        "Object",
    ),
    (
        "get",
        "/profiles/{id}/check-signin",
        "Last sign-in results by check name.",
        None,
        "Object",
    ),
    (
        "post",
        "/profiles/{id}/check-signin",
        "Run all checks headlessly or supply a check name in the name field.",
        Some("Object"),
        "Object",
    ),
    (
        "get",
        "/profiles/{id}/inspect",
        "Inspect an idle profile offline. Category sizes and site metadata only. Check warnings for incomplete data.",
        None,
        "Object",
    ),
    ("get", "/profiles/{id}", "One profile.", None, "Profile"),
    (
        "get",
        "/fingerprints",
        "Fingerprint presets for new profiles.",
        None,
        "Array",
    ),
    (
        "get",
        "/schedules",
        "Schedules with their next run.",
        None,
        "Array",
    ),
    (
        "get",
        "/schedules/{name}",
        "One schedule.",
        None,
        "Schedule",
    ),
    (
        "put",
        "/schedules/{name}",
        "Save a schedule.",
        Some("Schedule"),
        "Schedule",
    ),
    (
        "delete",
        "/schedules/{name}",
        "Delete a schedule.",
        None,
        "Object",
    ),
    (
        "post",
        "/schedules/{name}/run",
        "Run a schedule now.",
        None,
        "Run",
    ),
    (
        "get",
        "/files",
        "Files in a folder (query: root = out|scenarios|data, dir).",
        None,
        "Array",
    ),
    (
        "get",
        "/files/{path}",
        "Download a file; the first part of the path is the root.",
        None,
        "Binary",
    ),
    (
        "put",
        "/files/{path}",
        "Upload a file.",
        Some("Binary"),
        "Object",
    ),
    (
        "get",
        "/browsers",
        "Installed and available Chrome versions.",
        None,
        "Object",
    ),
    (
        "post",
        "/browsers",
        "Install a Chrome version.",
        Some("Object"),
        "Object",
    ),
    (
        "delete",
        "/browsers/{version}",
        "Remove an installed Chrome version.",
        None,
        "Object",
    ),
    (
        "get",
        "/keys",
        "API keys (never the keys themselves).",
        None,
        "Array",
    ),
    (
        "post",
        "/keys",
        "Create an API key: {name, scopes}. The answer is the only time the key is shown.",
        Some("Object"),
        "Object",
    ),
    ("delete", "/keys/{id}", "Revoke an API key.", None, "Object"),
    ("get", "/secrets", "Names of stored secrets.", None, "Array"),
    (
        "put",
        "/secrets/{name}",
        "Store a secret: {value}.",
        Some("Object"),
        "Object",
    ),
    (
        "delete",
        "/secrets/{name}",
        "Delete a secret.",
        None,
        "Object",
    ),
    (
        "get",
        "/sessions",
        "Open interactive browser sessions.",
        None,
        "Array",
    ),
    (
        "post",
        "/sessions",
        "Open a browser to try steps one at a time.",
        Some("SessionRequest"),
        "Object",
    ),
    (
        "get",
        "/sessions/{id}",
        "A session's page: URL, title, picture.",
        None,
        "Object",
    ),
    (
        "delete",
        "/sessions/{id}",
        "Close a session.",
        None,
        "Object",
    ),
    (
        "post",
        "/sessions/{id}/steps",
        "Run one step in a session.",
        Some("Object"),
        "Object",
    ),
    (
        "get",
        "/sessions/{id}/record",
        "Steps recorded so far.",
        None,
        "Object",
    ),
    (
        "post",
        "/sessions/{id}/record",
        "Start recording clicks and typing.",
        None,
        "Object",
    ),
    (
        "delete",
        "/sessions/{id}/record",
        "Stop recording; returns the steps.",
        None,
        "Object",
    ),
    (
        "get",
        "/sessions/{id}/pick",
        "The element picked on the page, if any.",
        None,
        "Object",
    ),
    (
        "post",
        "/sessions/{id}/pick",
        "Let the user pick an element on the page.",
        None,
        "Object",
    ),
    (
        "delete",
        "/sessions/{id}/pick",
        "Stop picking.",
        None,
        "Object",
    ),
    (
        "post",
        "/sessions/{id}/test-target",
        "How many elements a target matches.",
        Some("Object"),
        "Object",
    ),
    (
        "post",
        "/debug",
        "Start a scenario step by step.",
        Some("DebugRequest"),
        "Object",
    ),
    (
        "get",
        "/debug/{id}",
        "Where a debug run is and its variables.",
        None,
        "Object",
    ),
    ("delete", "/debug/{id}", "End a debug run.", None, "Object"),
    (
        "post",
        "/debug/{id}/{command}",
        "step, continue or goto.",
        Some("DebugControl"),
        "Object",
    ),
];

/// Turn a schemars schema into a component, moving its `$defs` next to it
/// so `$ref`s resolve inside this document.
fn add_schema<T: JsonSchema>(name: &str, components: &mut Map<String, Value>) {
    let mut schema = serde_json::to_value(schemars::schema_for!(T)).unwrap_or_default();
    if let Some(obj) = schema.as_object_mut() {
        obj.remove("$schema");
        if let Some(Value::Object(defs)) = obj.remove("$defs") {
            for (k, v) in defs {
                components.entry(k).or_insert(v);
            }
        }
    }
    components.insert(name.to_owned(), schema);
}

fn fix_refs(v: &mut Value) {
    match v {
        Value::Object(m) => {
            if let Some(Value::String(r)) = m.get_mut("$ref")
                && let Some(rest) = r.strip_prefix("#/$defs/")
            {
                *r = format!("#/components/schemas/{rest}");
            }
            m.values_mut().for_each(fix_refs);
        }
        Value::Array(a) => a.iter_mut().for_each(fix_refs),
        _ => {}
    }
}

fn content(kind: &str) -> Value {
    match kind {
        "Binary" => {
            json!({ "application/octet-stream": { "schema": { "type": "string", "format": "binary" } } })
        }
        "EventStream" => json!({ "text/event-stream": { "schema": { "type": "string" } } }),
        "Object" => json!({ "application/json": { "schema": { "type": "object" } } }),
        "Array" => json!({ "application/json": { "schema": { "type": "array", "items": {} } } }),
        "Run" => {
            json!({ "application/json": { "schema": { "type": "object", "description": "A run: id, state, jobs and their results." } } })
        }
        other => {
            json!({ "application/json": { "schema": { "$ref": format!("#/components/schemas/{other}") } } })
        }
    }
}

/// The whole document.
pub fn document() -> Value {
    let mut schemas = Map::new();
    add_schema::<crate::step_help::StepHelp>("StepHelp", &mut schemas);
    add_schema::<crate::settings::Settings>("Settings", &mut schemas);
    add_schema::<weave_schema::Scenario>("Scenario", &mut schemas);
    add_schema::<crate::rest::SiteIsolation>("SiteIsolation", &mut schemas);
    add_schema::<weave_schema::profile::CleanSpec>("CleanSpec", &mut schemas);
    add_schema::<weave_schema::Profile>("Profile", &mut schemas);
    add_schema::<crate::schedule::Schedule>("Schedule", &mut schemas);
    add_schema::<crate::app::RunRequest>("RunRequest", &mut schemas);
    add_schema::<crate::app::RunUpdate>("RunUpdate", &mut schemas);
    add_schema::<crate::app::SessionRequest>("SessionRequest", &mut schemas);
    add_schema::<crate::app::DebugRequest>("DebugRequest", &mut schemas);
    add_schema::<crate::app::DebugControl>("DebugControl", &mut schemas);
    schemas.insert(
        "Error".into(),
        json!({ "type": "object", "properties": { "error": { "type": "string" } }, "required": ["error"] }),
    );

    let mut paths = Map::new();
    for &(method, path, summary, body, response) in OPS {
        let m = Method::from_bytes(method.to_uppercase().as_bytes()).unwrap_or(Method::GET);
        let scope = if path == "/health" {
            "any key".to_owned()
        } else {
            format!(
                "the '{}' scope",
                rest_scope(&m, &format!("/api/v1{path}")).as_str()
            )
        };
        let mut params: Vec<Value> = path
            .split('/')
            .filter_map(|seg| seg.strip_prefix('{')?.strip_suffix('}'))
            .map(|name| json!({ "name": name, "in": "path", "required": true, "schema": { "type": "string" } }))
            .collect();
        let mut op = json!({
            "summary": summary,
            "description": format!("Needs {scope} when keys or a token are set."),
            "operationId": format!("{method}{}", path.replace(['/', '{', '}', '.', '-'], "_")),
            "tags": [path.trim_start_matches('/').split('/').next().unwrap_or("")],
            "responses": {
                "200": { "description": "OK", "content": content(response) },
                "default": { "description": "Error", "content": content("Error") }
            }
        });
        if path == "/app/settings" && method == "put" {
            op["responses"].as_object_mut().unwrap().remove("200");
            op["responses"]["204"] = json!({"description": "Saved"});
        }
        if path == "/profiles/{id}/clean" {
            op["description"] = json!(
                "Requires write for cache and history and profileAdmin for all other categories and overrides. Mixed requests require both. Saved protected hosts and one-time exclusions apply by default. Overriding saved protections requires overrideKeepSites and confirmOverride in addition to confirm."
            );
        }
        if path == "/profiles/{id}" && method == "patch" {
            op["description"] = json!(
                "Send changed fields only. Browser, fingerprint, data and data.afterRun merge by field. Requires write for general settings, cache and history. data.keepSites and cookie and storage retention require profileAdmin. Rules are inactive. Login storage, site isolation and browser executable require admin."
            );
            for (name, description) in [
                (
                    "confirmFingerprint",
                    "Sites may notice fingerprint changes. Changing presets regenerates the machine except locale and timezone.",
                ),
                (
                    "confirmStorage",
                    "Changing storage may require signing in again on every site.",
                ),
            ] {
                params.push(json!({"name":name,"in":"query","description":description,"schema":{"type":"boolean","default":false}}));
            }
        }
        if !params.is_empty() {
            op["parameters"] = Value::Array(params);
        }
        if let Some(b) = body {
            op["requestBody"] = json!({ "required": true, "content": content(b) });
        }
        paths
            .entry(path.to_owned())
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .expect("path item is an object")
            .insert(method.to_owned(), op);
    }

    let mut doc = json!({
        "openapi": "3.1.0",
        "info": {
            "title": "Weave API",
            "version": env!("CARGO_PKG_VERSION"),
            "description": "Build, run and schedule browser scenarios. The same capabilities are offered to AI agents over MCP at /mcp."
        },
        "servers": [{ "url": "/api/v1" }],
        "security": [{ "bearer": [] }, { "queryKey": [] }],
        "paths": paths,
        "components": {
            "schemas": schemas,
            "securitySchemes": {
                "bearer": { "type": "http", "scheme": "bearer", "description": "An API key (weave key create) or the server token." },
                "queryKey": { "type": "apiKey", "in": "query", "name": "key", "description": "The same key as ?key=, for clients that can't send headers." }
            }
        }
    });
    fix_refs(&mut doc);
    doc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_ref_resolves() {
        let doc = document();
        let text = doc.to_string();
        let schemas = doc["components"]["schemas"].as_object().unwrap();
        for part in text.split("\"$ref\":\"").skip(1) {
            let r = part.split('"').next().unwrap();
            let name = r.strip_prefix("#/components/schemas/").expect(r);
            assert!(schemas.contains_key(name), "missing {name}");
        }
        assert!(doc["paths"]["/runs"]["post"]["requestBody"].is_object());
    }
}
