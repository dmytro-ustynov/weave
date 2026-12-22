use serde_json::{Value, json};

/// One step, with outgoing edges referring to illustrative neighbour IDs.
pub(super) fn example(kind: &str) -> Value {
    let params = match kind {
        "browser.navigate" | "browser.newTab" => json!({"url":"https://example.com/"}),
        "browser.back" | "browser.reload" | "browser.closeTab" => json!({}),
        "browser.switchTab" => json!({"index":0}),
        "browser.setViewport" => json!({"width":1280,"height":800}),
        "browser.waitFor" => json!({"target":"main h1"}),
        "browser.exportCookies" => json!({"domain":"example.com","into":"cookies"}),
        "browser.importCookies" => json!({"path":"cookies.json","into":"loaded"}),
        "browser.clearCookies" => json!({"domain":"example.com","into":"removed"}),
        "browser.clearStorage" => json!({"origin":"https://example.com"}),
        "input.click" => json!({"target":"button[type=submit]"}),
        "input.type" => json!({"target":"input[name=q]","text":"summer"}),
        "input.press" => json!({"key":"Enter"}),
        "input.hover" => json!({"target":"#menu"}),
        "input.drag" => json!({"target":"#card","to":"#column"}),
        "input.scroll" => json!({"y":500}),
        "input.selectOption" => json!({"target":"select#language","value":"en"}),
        "input.uploadFile" => json!({"target":"input[type=file]","path":"report.csv"}),
        "page.extract" => json!({"target":"h1","into":"heading"}),
        "page.screenshot" => json!({"path":"page.png","fullPage":true}),
        "page.save" => json!({"format":"html","path":"page.html"}),
        "page.evaluate" => json!({"script":"document.title","into":"title"}),
        "net.download" => json!({"url":"https://example.com/report.csv","path":"report.csv"}),
        "net.httpRequest" => json!({"url":"https://example.com/","into":"response"}),
        "data.set" => json!({"name":"count","value":0}),
        "data.regex" => json!({"input":"Order 42","pattern":"[0-9]+","into":"number"}),
        "data.appendFile" => json!({"path":"results.txt","text":"{{title}}"}),
        "data.readFile" => json!({"path":"results.txt","lines":true,"into":"titles"}),
        "data.list" => json!({"op":"count","path":"tasks.txt","into":"remaining"}),
        "data.table" => json!({"op":"read","path":"orders.csv","into":"orders"}),
        "data.global" => json!({"op":"incr","name":"processed","into":"count"}),
        "data.parse" => json!({"input":"<h1>Orders</h1>","css":"h1","into":"heading"}),
        "data.text" => json!({"op":"trim","input":"  Orders  ","into":"title"}),
        "data.fake" => json!({"locale":"en","into":"person"}),
        "data.excelRead" => json!({"path":"report.xlsx","into":"rows"}),
        "data.excelWrite" => json!({"path":"report.xlsx","rows":[{"total":42}]}),
        "data.sql" => json!({"url":"sqlite:orders.db","query":"SELECT 1 AS n","into":"rows"}),
        "data.sheets" => {
            json!({"op":"read","spreadsheet":"{{inputs.sheetId}}","range":"Sheet1!A1:C10","into":"rows"})
        }
        "flow.if" => json!({"condition":"count > 0"}),
        "flow.retry" => json!({"counter":"attempt","max":3,"goto":"load"}),
        "flow.loop" => json!({"times":3,"counter":"iteration"}),
        "flow.forEach" => json!({"items":["a","b"],"as":"letter"}),
        "flow.switch" => json!({"value":"{{status}}","cases":{"ready":"process"}}),
        "flow.wait" => json!({"ms":500}),
        "flow.call" => {
            json!({"scenario":"lib/sum-orders","inputs":{"folder":"{{inputs.dataDir}}"},"into":"orders"})
        }
        "flow.end" => json!({"status":"ok","message":"Finished"}),
        "ext.runScript" => {
            json!({"script":"return { heading: document.querySelector('h1')?.textContent };"})
        }
        "ext.script" => json!({"script":"return [1, 2, 3].length;","into":"count"}),
        "ext.exec" => json!({"command":"node","args":["--version"],"into":"version"}),
        "ext.mcpCall" => json!({"url":"https://example.com/mcp","op":"list","into":"tools"}),
        "captcha.solve" => {
            json!({"kind":"image","target":"#challenge","inputTarget":"#answer","apiKey":"{{secret:solver}}","into":"answer"})
        }
        "otp.totp" => json!({"secret":"{{secret:totp}}","into":"code"}),
        "otp.email" => {
            json!({"host":"imap.example.com","user":"{{inputs.email}}","password":"{{secret:mail}}","into":"code"})
        }
        "otp.smsNumber" => {
            json!({"service":"5sim","apiKey":"{{secret:sms}}","product":"{{inputs.product}}","into":"sms"})
        }
        "otp.sms" => {
            json!({"service":"5sim","apiKey":"{{secret:sms}}","id":"{{sms.id}}","into":"code"})
        }
        _ => unreachable!("missing example for {kind}"),
    };
    let mut step = json!({"id":"example","type":kind,"params":params});
    match kind {
        "flow.if" => {
            step["then"] = json!("process");
            step["else"] = json!("done");
        }
        "flow.retry" => step["onExhausted"] = json!("done"),
        "flow.loop" | "flow.forEach" => {
            step["body"] = json!("process");
            step["next"] = json!("done");
        }
        "flow.end" => {}
        _ => step["next"] = json!("done"),
    }
    step
}

#[cfg(test)]
mod tests {
    use super::*;
    use weave_schema::{Scenario, Severity, steps::CATALOGUE, validate};

    #[test]
    fn every_example_validates_in_a_scenario() {
        for def in CATALOGUE {
            let step = example(def.kind);
            let body_next = if def.branches.contains(&"body") {
                "example"
            } else {
                "done"
            };
            let scenario = json!({
                "formatVersion": weave_schema::FORMAT_VERSION,
                "name": "Example",
                "start": "example",
                "steps": [
                    step,
                    {"id":"process","type":"flow.wait","params":{"ms":1},"next":body_next},
                    {"id":"load","type":"browser.reload","next":"done"},
                    {"id":"done","type":"flow.end"}
                ]
            });
            let parsed = Scenario::from_json(&scenario.to_string()).unwrap();
            let issues = validate(&parsed);
            assert!(
                issues.iter().all(|i| i.severity != Severity::Error),
                "{}: {issues:?}",
                def.kind
            );
        }
    }
}
