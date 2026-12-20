//! Plain-language help for each step type: what it does and what its
//! parameters mean. The editor shows it in the step list preview; the API
//! and MCP catalogue return it so agents can pick steps too.

/// Help for one step type.
#[derive(Debug, Clone, Copy)]
pub struct StepDoc {
    /// One or two sentences on what the step does.
    pub summary: &'static str,
    /// Every parameter the step reads, with a short explanation. Required
    /// ones are listed in [`crate::steps::StepDef::required`].
    pub params: &'static [(&'static str, &'static str)],
}

const TARGET: (&str, &str) = (
    "target",
    "The element to act on: a CSS selector, XPath, text or a list of fallbacks. Use the picker to fill it. The step waits up to 10 s (or its timeout) for it to appear; set wait to false to fail at once.",
);
const INTO: (&str, &str) = ("into", "Variable that receives the result.");
const PATH: (&str, &str) = (
    "path",
    "File path; relative paths are inside the run's output folder.",
);

/// Help for `kind`, if this build has any.
pub fn doc(kind: &str) -> Option<StepDoc> {
    let d = |summary, params| Some(StepDoc { summary, params });
    match kind {
        "browser.navigate" => d(
            "Open a web address in the current tab and wait for it to load. Sets `pageUrl` to where the browser ended up.",
            &[(
                "url",
                "Address to open, e.g. https://example.com or {{inputs.url}}.",
            )],
        ),
        "browser.back" => d("Go back one page, like the browser's Back button.", &[]),
        "browser.reload" => d("Reload the current page.", &[]),
        "browser.newTab" => d(
            "Open a new tab and switch to it.",
            &[("url", "Address to open in the new tab (optional).")],
        ),
        "browser.switchTab" => d(
            "Switch to another tab. Also picks up popups the page opened.",
            &[("index", "Tab number: 0 is the first tab, -1 the last.")],
        ),
        "browser.closeTab" => d("Close the current tab and switch to the previous one.", &[]),
        "browser.setViewport" => d(
            "Resize the page area of the window.",
            &[
                ("width", "Width in pixels."),
                ("height", "Height in pixels."),
            ],
        ),
        "browser.waitFor" => d(
            "Wait until an element appears on the page. Fails after the step's timeout (10 s by default).",
            &[TARGET],
        ),
        "browser.exportCookies" => d(
            "Save the browser's cookies to a file or a variable.",
            &[
                PATH,
                (
                    "into",
                    "Variable that receives the cookies instead of a file.",
                ),
                ("domain", "Only cookies of this domain."),
                ("format", "json (default) or netscape (cookies.txt)."),
            ],
        ),
        "browser.importCookies" => d(
            "Load cookies into the browser from a file or a variable.",
            &[
                PATH,
                (
                    "cookies",
                    "Cookies as JSON or cookies.txt text, instead of a file.",
                ),
                ("domain", "Only cookies of this domain."),
                (
                    "into",
                    "Variable that receives how many cookies were loaded.",
                ),
            ],
        ),
        "browser.clearCookies" => d(
            "Delete cookies: all of them, or one domain's.",
            &[
                ("domain", "Only this domain."),
                ("into", "Variable that receives how many were deleted."),
            ],
        ),
        "browser.clearStorage" => d(
            "Clear localStorage, sessionStorage, IndexedDB and caches of a site.",
            &[
                (
                    "origin",
                    "Site to clear, e.g. https://example.com. Default: the open page.",
                ),
                (
                    "types",
                    "What to clear, e.g. [\"localStorage\", \"cookies\"]. Default: all.",
                ),
            ],
        ),
        "input.click" => d(
            "Click an element with a real mouse event, moving the mouse like a person unless human input is off.",
            &[
                TARGET,
                (
                    "human",
                    "false to click instantly, without human-like movement.",
                ),
            ],
        ),
        "input.type" => d(
            "Click into a field and type text key by key, with human-like pauses.",
            &[
                TARGET,
                (
                    "text",
                    "Text to type; templates like {{inputs.email}} work.",
                ),
                ("human", "false to type instantly."),
            ],
        ),
        "input.press" => d(
            "Press a key or a combination on the focused element.",
            &[(
                "key",
                "Key name: Enter, Tab, Escape, ArrowDown, Control+A ...",
            )],
        ),
        "input.hover" => d(
            "Move the mouse over an element, e.g. to open a menu.",
            &[TARGET],
        ),
        "input.drag" => d(
            "Drag an element onto another element, or by a number of pixels.",
            &[
                TARGET,
                ("to", "Element to drop on."),
                ("x", "Or: pixels to the right."),
                ("y", "Or: pixels down."),
            ],
        ),
        "input.scroll" => d(
            "Scroll an element into view, or scroll the page by pixels.",
            &[
                ("target", "Element to scroll to."),
                ("x", "Or: pixels to the right."),
                ("y", "Or: pixels down (negative goes up)."),
            ],
        ),
        "input.selectOption" => d(
            "Pick an option in a dropdown by its value or visible text.",
            &[TARGET, ("value", "Option value or text.")],
        ),
        "input.uploadFile" => d(
            "Put one or more files into a file upload field.",
            &[TARGET, ("path", "File path, or a list of paths.")],
        ),
        "page.extract" => d(
            "Read the visible text of an element into a variable. For attributes or every match, use data.parse on the page.",
            &[TARGET, INTO],
        ),
        "page.screenshot" => d(
            "Save a PNG picture of the page.",
            &[
                PATH,
                (
                    "fullPage",
                    "true to capture the whole page, not just the visible part.",
                ),
            ],
        ),
        "page.save" => d(
            "Save the page as a file.",
            &[("format", "mhtml, html or pdf."), PATH],
        ),
        "page.evaluate" => d(
            "Run JavaScript in the page and keep what it returns.",
            &[("script", "JavaScript expression or function body."), INTO],
        ),
        "net.download" => d(
            "Download a file from an address, or click a link and catch the download.",
            &[
                PATH,
                ("url", "Address to download."),
                ("target", "Or: element to click."),
                ("into", "Variable that receives the saved file's path."),
            ],
        ),
        "net.httpRequest" => d(
            "Send an HTTP request with the browser's cookies, user agent and proxy. The result has status, headers and body.",
            &[
                ("url", "Address."),
                ("method", "GET (default), POST, PUT, DELETE ..."),
                ("headers", "Extra headers as an object."),
                ("body", "Request body: text, or an object sent as JSON."),
                INTO,
            ],
        ),
        "data.set" => d(
            "Set a variable to a value. Templates and numbers work.",
            &[
                ("name", "Variable name."),
                ("value", "New value, e.g. 0, \"text\", {{count}}."),
            ],
        ),
        "data.regex" => d(
            "Find text with a regular expression.",
            &[
                ("input", "Text to search, e.g. {{pageText}}."),
                ("pattern", "Regular expression."),
                (
                    "group",
                    "Capture group to keep (default 0, the whole match).",
                ),
                ("all", "true to keep every match as a list."),
                INTO,
            ],
        ),
        "data.appendFile" => d(
            "Add a line of text to the end of a file, e.g. one result per line.",
            &[PATH, ("text", "Text to add.")],
        ),
        "data.readFile" => d(
            "Read a text file into a variable.",
            &[PATH, INTO, ("lines", "true to get a list of lines.")],
        ),
        "data.list" => d(
            "A text file used as a list, one item per line, shared safely by every parallel job. Typical use: take the next account to work on.",
            &[
                (
                    "op",
                    "take (remove and return the first), get, add, count, contains, remove, read, shuffle, clear.",
                ),
                PATH,
                ("value", "Item to add, find or remove."),
                ("random", "true to take or get a random item."),
                (
                    "unique",
                    "true to skip adding an item that is already there.",
                ),
                INTO,
            ],
        ),
        "data.table" => d(
            "A CSV file used as a table, shared safely by every parallel job.",
            &[
                (
                    "op",
                    "take, get, add, count, find, read, update, remove, clear.",
                ),
                PATH,
                ("row", "Row to add, as an object of column: value."),
                (
                    "where",
                    "Which rows to find, update or remove, e.g. {\"status\": \"new\"}.",
                ),
                ("set", "Columns to change on update."),
                ("delimiter", "Column separator (default comma)."),
                INTO,
            ],
        ),
        "data.global" => d(
            "A value shared by every job and run in this Weave process, e.g. a counter of accounts made today.",
            &[
                ("op", "set, setIfMissing, get, incr, delete."),
                ("name", "Name of the shared value."),
                (
                    "value",
                    "Value to set, or how much to add with incr (default 1).",
                ),
                INTO,
            ],
        ),
        "data.parse" => d(
            "Pick data out of JSON (with JSONPath) or HTML/XML (with CSS or XPath).",
            &[
                ("input", "The text to parse, e.g. {{response.body}}."),
                ("json", "JSONPath, e.g. $.items[0].name."),
                ("css", "Or: CSS selector."),
                ("xpath", "Or: XPath."),
                ("attr", "Attribute to read instead of the text."),
                ("all", "true to keep every match as a list."),
                INTO,
            ],
        ),
        "data.text" => d(
            "Text tools: spintax, random strings, UUIDs, transliteration, case, replace, split, join, hashes, base64, URL encoding, math and dates.",
            &[
                (
                    "op",
                    "spin, random, number, uuid, translit, upper, lower, title, trim, length, replace, split, join, substring, between, base64, unbase64, urlencode, urldecode, md5, sha1, sha256, math, now.",
                ),
                ("input", "Text to work on."),
                (
                    "chars",
                    "For random: letters, digits, alnum, hex, or your own characters.",
                ),
                ("length", "For random: how many characters."),
                ("min", "For number: lowest value."),
                ("max", "For number: highest value."),
                INTO,
            ],
        ),
        "data.fake" => d(
            "Make up a person: first and last name, login, e-mail, password, birthday and phone. Sets them as one object.",
            &[
                ("locale", "en (default) or uk."),
                ("gender", "male, female, or random by default."),
                ("domain", "E-mail domain, e.g. gmail.com."),
                (
                    "into",
                    "Variable that receives the person (default person).",
                ),
            ],
        ),
        "data.excelRead" => d(
            "Read a sheet of an .xlsx, .xls or .ods file as a list of rows.",
            &[
                PATH,
                ("sheet", "Sheet name (default: the first)."),
                (
                    "header",
                    "true (default) to use the first row as column names.",
                ),
                INTO,
            ],
        ),
        "data.excelWrite" => d(
            "Write rows to an .xlsx file.",
            &[
                PATH,
                ("rows", "List of rows: objects or lists."),
                ("sheet", "Sheet name."),
                ("append", "true to add after existing rows."),
            ],
        ),
        "data.sql" => d(
            "Run a query on SQLite, PostgreSQL or MySQL/MariaDB. SELECT returns rows; other statements return how many rows changed.",
            &[
                (
                    "url",
                    "Database address, e.g. sqlite:data.db or postgres://user:pass@host/db.",
                ),
                (
                    "query",
                    "SQL. Use $1, $2 (PostgreSQL) or ? (others) for values.",
                ),
                ("params", "Values for the placeholders, as a list."),
                INTO,
            ],
        ),
        "data.sheets" => d(
            "Read or write Google Sheets with a service account.",
            &[
                ("op", "read, append, update, clear."),
                ("spreadsheet", "Spreadsheet id or link."),
                ("range", "Range, e.g. Sheet1!A1:C."),
                ("values", "Rows to write."),
                ("credentials", "Service account JSON key file or secret."),
                ("header", "true to read rows as objects by the first row."),
                INTO,
            ],
        ),
        "flow.if" => d(
            "Go one way or another. Follows `then` when the condition holds, else `else`.",
            &[(
                "condition",
                "Condition, e.g. count > 3 or status == \"ok\".",
            )],
        ),
        "flow.retry" => d(
            "Jump back to an earlier step, up to `max` times. After that, follows `onExhausted`.",
            &[
                ("counter", "Variable that counts the attempts."),
                ("max", "Most attempts."),
                ("goto", "Step to jump back to."),
            ],
        ),
        "flow.loop" => d(
            "Repeat the steps on its `body` edge a number of times, or while a condition holds; then go on to `next`.",
            &[
                ("times", "How many times."),
                ("while", "Or: keep going while this condition holds."),
                (
                    "counter",
                    "Variable with the round number, from 1 (default loop).",
                ),
                ("max", "Safety limit of rounds for while."),
            ],
        ),
        "flow.forEach" => d(
            "Run the steps on its `body` edge once for every item of a list; then go on to `next`.",
            &[
                (
                    "items",
                    "The list, or a variable holding one, e.g. {{rows}}.",
                ),
                ("as", "Variable with the current item (default item)."),
                (
                    "index",
                    "Variable with the item's position, from 0 (default index).",
                ),
            ],
        ),
        "flow.switch" => d(
            "Jump to one of several steps by a value. Unknown values go to `else`, or `next`.",
            &[
                ("value", "Value to look at, e.g. {{status}}."),
                (
                    "cases",
                    "Value to step, e.g. {\"ok\": \"save\", \"ban\": \"stop\"}.",
                ),
            ],
        ),
        "flow.wait" => d(
            "Pause for a while.",
            &[("ms", "How long, in milliseconds (1000 = 1 second).")],
        ),
        "flow.call" => d(
            "Run another scenario on the same browser, like a function. Its variables come back.",
            &[
                ("scenario", "Scenario name."),
                ("inputs", "Inputs to pass, as an object."),
                INTO,
            ],
        ),
        "flow.end" => d(
            "Finish the job here, as ok or failed, with a message.",
            &[
                ("status", "ok (default) or error."),
                ("message", "Text shown in the results."),
            ],
        ),
        "ext.runScript" => d(
            "Run JavaScript in the page. It gets (vars, inputs); an object it returns becomes variables.",
            &[("script", "JavaScript code."), ("file", "Or: a .js file.")],
        ),
        "ext.script" => d(
            "Run JavaScript inside Weave, not the page: files, folders, CSV and JSON.",
            &[
                ("script", "JavaScript code."),
                ("file", "Or: a .js file."),
                INTO,
            ],
        ),
        "ext.exec" => d(
            "Run a program or a shell command on this computer. Needs exec to be allowed.",
            &[
                ("command", "Program to run."),
                ("args", "Its arguments, as a list."),
                ("shell", "Or: a whole shell command line."),
                ("cwd", "Folder to run in."),
                ("env", "Extra environment variables."),
                ("stdin", "Text to send to its input."),
                INTO,
            ],
        ),
        "ext.mcpCall" => d(
            "Call a tool on another MCP server, over HTTP or by starting it as a program.",
            &[
                ("url", "The server's MCP address, such as https://host/mcp."),
                (
                    "token",
                    "Bearer token or API key for it; better kept as a secret.",
                ),
                ("headers", "Extra HTTP headers."),
                (
                    "command",
                    "Or: a program that serves MCP on its input and output. Needs exec to be allowed.",
                ),
                ("args", "The program's arguments, as a list."),
                ("env", "Extra environment variables for the program."),
                (
                    "op",
                    "call (default) or list, which lists the server's tools.",
                ),
                ("tool", "Name of the tool to call."),
                ("arguments", "The tool's arguments, as an object."),
                (
                    "allowFail",
                    "Carry on when the tool reports an error (isError is then true).",
                ),
                (
                    "into",
                    "Variable for the result (default mcp): isError, text, json and content.",
                ),
            ],
        ),
        "captcha.solve" => d(
            "Solve a captcha through a solving service and put the answer into the page.",
            &[
                (
                    "kind",
                    "recaptchaV2, recaptchaV3, hcaptcha, turnstile or image.",
                ),
                (
                    "apiKey",
                    "Your key for the service; better kept as a secret.",
                ),
                ("service", "Solving service (default 2captcha)."),
                ("siteKey", "Site key; found on the page when left out."),
                ("action", "reCAPTCHA v3 action."),
                ("target", "For image: the captcha picture."),
                (
                    "inputTarget",
                    "For image: the field to type the answer into.",
                ),
                ("pollMs", "How often to ask the service."),
                INTO,
            ],
        ),
        "otp.totp" => d(
            "Make a code from an authenticator secret, like Google Authenticator.",
            &[
                ("secret", "The secret or an otpauth:// link."),
                (
                    "minValidSec",
                    "Wait for a fresh code when fewer seconds are left.",
                ),
                ("into", "Variable that receives the code (default otp)."),
            ],
        ),
        "otp.email" => d(
            "Wait for an e-mail over IMAP and take the code or link from it.",
            &[
                ("host", "IMAP server, e.g. imap.gmail.com."),
                ("port", "Port (default 993)."),
                ("user", "Mailbox login."),
                (
                    "password",
                    "Mailbox or app password; better kept as a secret.",
                ),
                ("folder", "Folder (default INBOX)."),
                ("from", "Only mail from this sender."),
                ("subject", "Only mail whose subject contains this."),
                ("pattern", "Regex for the code or link."),
                (
                    "lookBackSec",
                    "Also accept mail that arrived this many seconds ago.",
                ),
                ("pollMs", "How often to check."),
                INTO,
            ],
        ),
        "otp.smsNumber" => d(
            "Rent a phone number from an SMS service for a site's sign-up.",
            &[
                ("service", "SMS service."),
                ("apiKey", "Your key for the service."),
                ("product", "Which site the number is for."),
                ("country", "Country of the number."),
                ("operator", "Mobile operator."),
                ("into", "Variable that receives the number and its id."),
            ],
        ),
        "otp.sms" => d(
            "Wait for the SMS code on a rented number.",
            &[
                ("service", "SMS service."),
                ("apiKey", "Your key for the service."),
                ("id", "The rental id from otp.smsNumber."),
                ("pattern", "Regex for the code."),
                ("pollMs", "How often to check."),
                INTO,
            ],
        ),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_step_has_help_naming_its_required_params() {
        for def in crate::steps::CATALOGUE {
            let doc = super::doc(def.kind).unwrap_or_else(|| panic!("no help for {}", def.kind));
            for r in def.required {
                assert!(
                    doc.params.iter().any(|(n, _)| n == r),
                    "{}: help does not explain required param {r}",
                    def.kind
                );
            }
        }
    }
}
