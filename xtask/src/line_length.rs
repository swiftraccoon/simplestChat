//! Over-length line ratchet for first-party Rust.
//!
//! rustfmt wraps every statement it can; a statement it cannot wrap (a string
//! literal longer than the line) is left as is and silently exceeds the
//! width. This check scans first-party `src` trees, excluding `tests.rs`,
//! `*_tests.rs` and top-level inline `#[cfg(test)]` modules. Other test-support
//! files in those trees participate. `--update` can only lower the allowance.

use anyhow::{Context, Result, bail};
use std::fs;
use std::path::{Path, PathBuf};

pub(crate) const MAX_WIDTH: usize = 100;
const ALLOWANCE_FILE: &str = "xtask/line-length-allowance.txt";
const ROOTS: [&str; 4] = ["src", "load_tests/src", "xtask/src", "ops/src"];
/// Each crate under this directory contributes its `src` tree, like `ops/src`.
const CRATES: &str = "crates";

pub(crate) fn run(root: &Path, arguments: &[String]) -> Result<()> {
    let update = match arguments {
        [] => false,
        [flag] if flag == "--update" => true,
        _ => bail!("line-length takes no argument other than --update"),
    };
    let allowance_path = root.join(ALLOWANCE_FILE);
    let mut offenders = Vec::new();
    for directory in ROOTS {
        collect(&root.join(directory), root, &mut offenders)?;
    }
    for directory in crate_sources(root)? {
        collect(&directory, root, &mut offenders)?;
    }
    offenders.sort();
    let count = offenders.len();
    let allowance: usize = fs::read_to_string(&allowance_path)
        .with_context(|| format!("reading {}", allowance_path.display()))?
        .trim()
        .parse()
        .context("the allowance file holds one integer")?;
    if count > allowance {
        for offender in &offenders {
            eprintln!("{offender}");
        }
        bail!(
            "{count} checked Rust lines exceed {MAX_WIDTH} columns; the allowance is {allowance}. \
             Move long SQL and messages into multi-line literals, or lower the debt and run \
             `cargo run -q -p xtask -- line-length --update`"
        );
    }
    if update {
        fs::write(&allowance_path, format!("{count}\n"))
            .with_context(|| format!("writing {}", allowance_path.display()))?;
        println!("line-length: allowance set to {count}");
        return Ok(());
    }
    println!("line-length: {count} over-length lines within the allowance of {allowance}");
    Ok(())
}

/// The `src` tree of every crate under `crates/`, in name order. A crate's
/// tests, benches, examples and build script are not production code.
fn crate_sources(root: &Path) -> Result<Vec<PathBuf>> {
    let crates = root.join(CRATES);
    let mut sources = Vec::new();
    for entry in fs::read_dir(&crates).with_context(|| format!("reading {}", crates.display()))? {
        let source = entry?.path().join("src");
        if source.is_dir() {
            sources.push(source);
        }
    }
    sources.sort();
    Ok(sources)
}

/// Scan the conventional source inventory described in the module documentation.
fn collect(directory: &Path, root: &Path, offenders: &mut Vec<String>) -> Result<()> {
    let mut entries: Vec<PathBuf> = fs::read_dir(directory)
        .with_context(|| format!("reading {}", directory.display()))?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<std::io::Result<_>>()?;
    entries.sort();
    for path in entries {
        if path.is_dir() {
            collect(&path, root, offenders)?;
            continue;
        }
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if !name.ends_with(".rs") || name == "tests.rs" || name.ends_with("_tests.rs") {
            continue;
        }
        let text =
            fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
        let relative = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .display()
            .to_string();
        for (index, line) in production_lines(&text) {
            if line.chars().count() > MAX_WIDTH {
                offenders.push(format!(
                    "{relative}:{}: {} columns",
                    index + 1,
                    line.chars().count()
                ));
            }
        }
    }
    Ok(())
}

/// Lines outside `#[cfg(test)] mod … { … }` blocks, with their zero-based index.
fn production_lines(text: &str) -> Vec<(usize, &str)> {
    let lines: Vec<&str> = text.lines().collect();
    let mut result = Vec::with_capacity(lines.len());
    let mut index = 0;
    while index < lines.len() {
        if lines[index].starts_with("#[cfg(test)]") {
            let mut header = index + 1;
            while header < lines.len() && header < index + 4 && lines[header].starts_with("#[") {
                header += 1;
            }
            if header < lines.len() && is_module_start(lines[header]) {
                let mut end = header + 1;
                while end < lines.len() && !lines[end].starts_with('}') {
                    end += 1;
                }
                index = end + 1;
                continue;
            }
        }
        result.push((index, lines[index]));
        index += 1;
    }
    result
}

fn is_module_start(line: &str) -> bool {
    let rest = line
        .strip_prefix("pub(crate) ")
        .or_else(|| line.strip_prefix("pub(super) "))
        .or_else(|| line.strip_prefix("pub "))
        .unwrap_or(line);
    rest.starts_with("mod ") && rest.trim_end().ends_with('{')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_test_modules_are_excluded_from_production_lines() {
        let text = "fn a() {}\n#[cfg(test)]\nmod tests {\n    fn long() {}\n}\nfn b() {}\n";
        let lines: Vec<&str> = production_lines(text).into_iter().map(|(_, l)| l).collect();
        assert_eq!(lines, ["fn a() {}", "fn b() {}"]);
    }

    #[test]
    fn a_cfg_test_item_that_is_not_a_module_stays_in_production_text() {
        let text = "#[cfg(test)]\nuse std::fmt;\nfn a() {}\n";
        assert_eq!(production_lines(text).len(), 3);
    }

    struct Fixture(PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    /// An owned checkout holding every ratchet root and a zero allowance.
    fn fixture(label: &str) -> Fixture {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let fixture = Fixture(std::env::temp_dir().join(format!(
            "{label} width {} {}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        )));
        fs::create_dir(&fixture.0).unwrap();
        for directory in [
            "src",
            "load_tests/src",
            "xtask/src",
            "ops/src/release",
            CRATES,
        ] {
            fs::create_dir_all(fixture.0.join(directory)).unwrap();
        }
        fs::write(fixture.0.join(ALLOWANCE_FILE), "0\n").unwrap();
        fixture
    }

    #[test]
    fn operations_sources_share_the_existing_production_width_ratchet() {
        let fixture = fixture("operations");
        let source = fixture.0.join("ops/src/release/manifest.rs");
        fs::write(&source, "x".repeat(MAX_WIDTH + 1)).unwrap();
        let error = run(&fixture.0, &[]).unwrap_err().to_string();
        assert!(error.contains("1 checked Rust lines"));
        assert_eq!(
            fs::read_to_string(fixture.0.join(ALLOWANCE_FILE)).unwrap(),
            "0\n"
        );
        fs::write(&source, "x".repeat(MAX_WIDTH)).unwrap();
        fs::write(
            fixture.0.join("ops/src/release/manifest_tests.rs"),
            "x".repeat(200),
        )
        .unwrap();
        run(&fixture.0, &[]).unwrap();
    }

    #[test]
    fn an_update_cannot_raise_the_allowance_or_count_test_modules() {
        let fixture = fixture("no growth");
        fs::write(fixture.0.join("src/tests.rs"), "x".repeat(140)).unwrap();
        run(&fixture.0, &[]).unwrap();
        fs::write(fixture.0.join("src/app.rs"), "x".repeat(140)).unwrap();
        assert!(run(&fixture.0, &["--update".into()]).is_err());
        assert_eq!(
            fs::read_to_string(fixture.0.join(ALLOWANCE_FILE)).unwrap(),
            "0\n"
        );
    }

    #[test]
    fn each_crate_contributes_only_its_src_tree() {
        let fixture = fixture("crates");
        let toolkit = fixture.0.join("crates/toolkit");
        for directory in ["src", "tests", "benches", "examples"] {
            fs::create_dir_all(toolkit.join(directory)).unwrap();
        }
        let long = "x".repeat(MAX_WIDTH + 1);
        for path in [
            "build.rs",
            "tests/cli.rs",
            "benches/speed.rs",
            "examples/demo.rs",
        ] {
            fs::write(toolkit.join(path), &long).unwrap();
        }
        fs::write(fixture.0.join("crates/stray.rs"), &long).unwrap();
        run(&fixture.0, &[]).unwrap();
        fs::write(toolkit.join("src/lib.rs"), &long).unwrap();
        let error = run(&fixture.0, &[]).unwrap_err().to_string();
        assert!(error.contains("1 checked Rust lines"), "{error}");
    }
}
