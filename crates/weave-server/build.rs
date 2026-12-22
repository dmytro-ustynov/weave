use std::path::Path;
use std::process::Command;

fn git(root: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .current_dir(root)
        .args(args)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let value = String::from_utf8(output.stdout).ok()?;
    Some(value.trim().to_owned()).filter(|s| !s.is_empty())
}

fn describe(root: &Path) -> Option<(String, String)> {
    // An exported source tree can sit inside another checkout in CI.
    // Never report the enclosing repository's revision.
    if !root.join(".git").exists() {
        return None;
    }
    let branch = git(root, &["symbolic-ref", "-q", "HEAD"]);
    for name in ["HEAD", "packed-refs", "refs/tags"]
        .into_iter()
        .chain(branch.as_deref())
    {
        if let Some(path) = git(root, &["rev-parse", "--git-path", name]) {
            let path = root.join(path);
            if path.exists() {
                println!("cargo:rerun-if-changed={}", path.display());
            }
        }
    }
    // --long retains the commit even on an exact release tag.
    let build = git(
        root,
        &[
            "describe", "--tags", "--match", "v[0-9]*", "--long", "--always",
        ],
    )?;
    let commit = git(root, &["rev-parse", "--verify", "HEAD"])?;
    Some((build, commit))
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    println!("cargo:rustc-check-cfg=cfg(weave_skill)");
    let (build, commit) = describe(&root).unwrap_or_else(|| ("unknown".into(), "unknown".into()));
    println!("cargo:rustc-env=WEAVE_COMMIT={commit}");
    println!("cargo:rustc-env=WEAVE_BUILD={build}");
}
