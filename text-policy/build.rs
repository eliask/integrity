use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let package = Path::new(env!("CARGO_MANIFEST_DIR"));
    // A packaged crate names the commit `cargo package` recorded, even when vendored inside another
    // repository; a checkout names its HEAD.
    let packaged = package.join(".cargo_vcs_info.json");
    let revision = if packaged.exists() {
        packaged_revision(&packaged)
    } else {
        [Some(package), package.parent()]
            .into_iter()
            .flatten()
            .find(|path| path.join(".git").exists())
            .and_then(source_revision)
    };
    println!(
        "cargo:rustc-env=TEXT_INSPECT_SOURCE_REVISION={}",
        revision.as_deref().unwrap_or("unknown")
    );
}

fn source_revision(root: &Path) -> Option<String> {
    let git = |args: &[&str]| {
        let output = Command::new("git")
            .current_dir(root)
            .arg("--no-optional-locks")
            .args(args)
            .output()
            .ok()?;
        let stdout = output.status.success().then_some(output.stdout)?;
        Some(String::from_utf8(stdout).ok()?.trim_end().to_owned())
    };

    let metadata = root.join(".git");
    if metadata.is_file() {
        println!("cargo:rerun-if-changed={}", metadata.display());
    }
    let head_ref = git(&["symbolic-ref", "--quiet", "HEAD"]);
    for name in [Some("HEAD"), Some("packed-refs"), head_ref.as_deref()]
        .into_iter()
        .flatten()
    {
        if let Some(path) = git(&["rev-parse", "--path-format=absolute", "--git-path", name]) {
            let path = PathBuf::from(path);
            // Watch the containing ref directory if a loose ref does not exist yet.
            if let Some(existing) = path.ancestors().find(|ancestor| ancestor.exists()) {
                println!("cargo:rerun-if-changed={}", existing.display());
            }
        }
    }

    git(&["rev-parse", "--verify", "HEAD"])
        .filter(|id| matches!(id.len(), 40 | 64) && id.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

/// The commit in `cargo package`'s `.cargo_vcs_info.json`, unless it recorded a dirty tree.
fn packaged_revision(info: &Path) -> Option<String> {
    let text = std::fs::read_to_string(info).ok()?;
    let field = |key: &str| {
        let rest = text.split_once(&format!("\"{key}\":"))?.1.trim_start();
        Some(
            rest.split([',', '\n', '}'])
                .next()?
                .trim()
                .trim_matches('"')
                .to_owned(),
        )
    };
    if field("dirty").as_deref() == Some("true") {
        return None;
    }
    field("sha1")
        .filter(|id| matches!(id.len(), 40 | 64) && id.bytes().all(|byte| byte.is_ascii_hexdigit()))
}
