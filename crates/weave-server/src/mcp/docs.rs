//! Markdown compiled into this binary. Resource requests only look up entries
//! in the catalogue, so a URI never becomes a filesystem path.
use rmcp::model::{Resource, ResourceContents};

macro_rules! guide {
    ($($file:literal),+ $(,)?) => {
        &[$(($file, include_str!(concat!("../../../../docs/guide/", $file)))),+]
    };
}

const GUIDE: &[(&str, &str)] = guide![
    "README.md",
    "01-core-ideas.md",
    "02-first-scenario.md",
    "03-editor.md",
    "04-targets.md",
    "05-variables.md",
    "06-flow.md",
    "07-data.md",
    "08-running.md",
    "09-profiles.md",
    "10-debugging.md",
    "11-automation.md",
    "12-api-mcp.md",
];

// Public exports omit the private skill. The server must never look for a
// replacement in the runtime workspace.
#[cfg(weave_skill)]
pub(super) const SKILL: Option<&str> = Some(include_str!("../../../../SKILL.md"));
#[cfg(not(weave_skill))]
pub(super) const SKILL: Option<&str> = None;

const SKILL_URI: &str = "weave://docs/skill";
const GUIDE_URI: &str = "weave://docs/guide/";
const MARKDOWN: &str = "text/markdown";

pub(super) fn resources() -> impl Iterator<Item = Resource> {
    GUIDE
        .iter()
        .map(|(file, text)| {
            let title = text.lines().next().unwrap_or(file).trim_start_matches("# ");
            Resource::new(format!("{GUIDE_URI}{file}"), title).with_mime_type(MARKDOWN)
        })
        .chain(
            SKILL
                .map(|_| Resource::new(SKILL_URI, "Weave workflow skill").with_mime_type(MARKDOWN)),
        )
}

pub(super) fn read(uri: &str) -> Option<ResourceContents> {
    let text = if uri == SKILL_URI {
        SKILL?
    } else {
        let file = uri.strip_prefix(GUIDE_URI)?;
        GUIDE.iter().find(|(name, _)| *name == file)?.1
    };
    Some(ResourceContents::text(text, uri).with_mime_type(MARKDOWN))
}
