//! Check that the committed Unicode 18 tables are reproducible from the
//! vendored input files. The gate checks their SHA-256 hashes before testing.

#![forbid(unsafe_code)]

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

#[cfg(unix)]
fn create_private_dir(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    let mut builder = fs::DirBuilder::new();
    builder.mode(0o700);
    builder.create(path)
}

#[cfg(not(unix))]
fn create_private_dir(path: &Path) -> io::Result<()> {
    fs::create_dir(path)
}

struct TempDir {
    path: PathBuf,
    removed: bool,
}

impl TempDir {
    fn new() -> io::Result<Self> {
        // Only delete directories that this process successfully created.
        for _ in 0..100 {
            let count = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
            let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
                .join(format!("text-policy-repro-{}-{count}", std::process::id()));
            match create_private_dir(&path) {
                Ok(()) => {
                    return Ok(Self {
                        path,
                        removed: false,
                    });
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "could not reserve a Unicode reproducibility test directory",
        ))
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn remove(&mut self) -> io::Result<()> {
        fs::remove_dir_all(&self.path)?;
        self.removed = true;
        Ok(())
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        if !self.removed {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

fn run(command: &mut Command) -> io::Result<Output> {
    let label = format!("{command:?}");
    let output = command.output()?;
    if !output.status.success() {
        return Err(io::Error::other(format!(
            "{label} failed ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        )));
    }
    Ok(output)
}

fn compile_generator(source: &Path, executable: &Path) -> io::Result<()> {
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    run(Command::new(rustc)
        .arg("--edition=2024")
        .arg("-O")
        .arg("-D")
        .arg("warnings")
        .arg(source)
        .arg("-o")
        .arg(executable))
    .map(|_| ())
}

fn generate_policy_tables(root: &Path, input: &Path, working: &Path) -> io::Result<()> {
    let properties = run(Command::new("uv")
        .args(["run", "--offline", "--no-project", "python", "-I"])
        .arg(root.join("tools/generate_policy.py"))
        .arg(input)
        .arg(working.join("generated_properties.rs"))
        .arg(working.join("transform_tables.rs")))?;
    // The audit is printed to a console, whose encoding on Windows cannot show every character,
    // so it names characters by code point and name only.
    assert!(
        properties.stdout.is_ascii(),
        "the policy-table audit printed a non-ASCII byte"
    );
    let audit = String::from_utf8_lossy(&properties.stdout);
    assert_eq!(
        audit
            .lines()
            .filter(|line| line.contains("@1  "))
            .collect::<Vec<_>>(),
        [
            "latin-text@1  +2 -0",
            "greek-text@1  +181 -0",
            "cyrillic-text@1  +4 -0",
            "east-asian-text@1  +3484 -0",
        ]
    );
    assert!(
        audit
            .lines()
            .any(|line| line == "  + U+02BB MODIFIER LETTER TURNED COMMA")
    );
    assert!(
        audit
            .lines()
            .any(|line| line == "  + U+02BC MODIFIER LETTER APOSTROPHE")
    );
    assert!(
        audit
            .lines()
            .any(|line| line == "  + U+3007 IDEOGRAPHIC NUMBER ZERO")
    );
    Ok(())
}

fn generate_unicode_tables(root: &Path, input: &Path, working: &Path) -> io::Result<()> {
    run(Command::new("uv")
        .args(["run", "--offline", "--no-project", "python", "-I"])
        .arg(root.join("tools/generate_properties.py"))
        .arg(input)
        .arg(working.join("generated_properties.rs"))
        .arg(working.join("generated_scalar_names.rs"))
        .arg(working.join("generated_anatomy.rs")))?;
    let normalization_generator =
        working.join(format!("normalization{}", std::env::consts::EXE_SUFFIX));
    compile_generator(
        &root.join("src/normalization/generate.rs"),
        &normalization_generator,
    )?;
    run(Command::new(normalization_generator)
        .arg(input)
        .arg(working.join("generated_normalization")))?;
    Ok(())
}

fn same_bytes(expected: &Path, actual: &Path) -> io::Result<()> {
    let expected_bytes = fs::read(expected)?;
    let actual_bytes = fs::read(actual)?;
    if expected_bytes != actual_bytes {
        return Err(io::Error::other(format!(
            "generated output differs: {}",
            expected.display()
        )));
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn generator_working_directory_is_not_accessible_to_other_users() -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut temp = TempDir::new()?;
    let mode = fs::metadata(temp.path())?.permissions().mode();
    assert_eq!(mode & 0o077, 0);
    temp.remove()
}

#[test]
fn pinned_unicode_18_inputs_reproduce_policy_tables() -> io::Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut temp = TempDir::new()?;
    let input = root.join("../bounded-unicode/tools/ucd-18.0.0");
    generate_policy_tables(root, &input, temp.path())?;
    same_bytes(
        &root.join("src/generated_properties.rs"),
        &temp.path().join("generated_properties.rs"),
    )?;
    same_bytes(
        &root.join("src/transform/compat/tables.rs"),
        &temp.path().join("transform_tables.rs"),
    )?;
    temp.remove()
}

#[test]
fn same_bytes_rejects_differing_files() -> io::Result<()> {
    let mut temp = TempDir::new()?;
    let a = temp.path().join("a.rs");
    let b = temp.path().join("b.rs");
    fs::write(&a, b"one")?;
    fs::write(&b, b"two")?;
    same_bytes(&a, &a)?;
    let err = match same_bytes(&a, &b) {
        Ok(()) => return Err(io::Error::other("same_bytes accepted differing files")),
        Err(err) => err,
    };
    assert!(
        err.to_string().contains("generated output differs"),
        "unexpected error: {err}"
    );
    temp.remove()
}

#[test]
fn pinned_unicode_18_inputs_reproduce_unicode_tables() -> io::Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../bounded-unicode");
    let mut temp = TempDir::new()?;
    generate_unicode_tables(&root, &root.join("tools/ucd-18.0.0"), temp.path())?;
    same_bytes(
        &root.join("src/generated_properties.rs"),
        &temp.path().join("generated_properties.rs"),
    )?;
    same_bytes(
        &root.join("src/generated_scalar_names.rs"),
        &temp.path().join("generated_scalar_names.rs"),
    )?;
    same_bytes(
        &root.join("src/generated_anatomy.rs"),
        &temp.path().join("generated_anatomy.rs"),
    )?;
    for name in ["combining_class.rs", "decomposition.rs", "composition.rs"] {
        same_bytes(
            &root.join("src/normalization").join(name),
            &temp.path().join("generated_normalization").join(name),
        )?;
    }
    temp.remove()
}
