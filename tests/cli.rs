//! Runs the real binary on saved closures.

use std::{
    fs,
    path::PathBuf,
    process::{Command, Stdio},
};

use serde_json::Value;

fn fixture(name: &str) -> String {
    format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))
}

/// A fresh directory for one test.
fn scratch(test: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(test);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn command(args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_nix-bloat"));
    command.args(args);
    command
}

fn stdout(command: &mut Command) -> String {
    let output = command.output().unwrap();
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    String::from_utf8(output.stdout).unwrap()
}

fn json(args: &[&str]) -> Value {
    serde_json::from_str(&stdout(&mut command(args))).unwrap()
}

fn failure(command: &mut Command) -> String {
    let output = command.output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    String::from_utf8(output.stderr).unwrap()
}

#[test]
fn analyze_prints_exact_diamond_sizes() {
    let result = json(&["analyze", "--json", "--input", &fixture("diamond.json")]);
    assert_eq!(result["total_bytes"], 15_100);
    let sizes: Vec<_> = result["packages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            let bytes = |key: &str| p[key].as_u64().unwrap();
            (
                p["name"].as_str().unwrap(),
                bytes("unique_bytes"),
                bytes("shared_bytes"),
                bytes("closure_bytes"),
                bytes("nar_bytes"),
            )
        })
        .collect();
    assert_eq!(
        sizes,
        [
            ("right-1.0", 6000, 8000, 14_000, 2000),
            ("left-1.0", 1000, 8000, 9000, 1000),
        ]
    );
}

#[test]
fn analyze_sorts_and_truncates() {
    let file = fixture("generation-41.json");
    let first = |sort| {
        let result = json(&["analyze", &file, "--sort", sort, "--top", "1", "--json"]);
        assert_eq!(result["packages"].as_array().unwrap().len(), 1);
        assert_eq!(result["package_count"], 12);
        result["packages"][0]["name"].as_str().unwrap().to_owned()
    };
    assert_eq!(first("unique"), "texlive-2025");
    assert_eq!(first("closure"), "texlive-2025");
    assert_eq!(first("nar"), "rustc-1.91.0");

    let text = stdout(&mut command(&["analyze", &file, "--top", "2"]));
    assert!(text.contains("PACKAGE"), "{text}");
    assert!(text.contains("10 more not shown"), "{text}");
}

#[test]
fn analyze_shows_that_a_needed_package_frees_nothing() {
    let result = json(&["analyze", &fixture("generation-41.json"), "--json"]);
    let packages = result["packages"].as_array().unwrap();
    let python = packages
        .iter()
        .find(|p| p["name"] == "python3-3.13.9")
        .unwrap();
    assert_eq!(python["unique_bytes"], 0);
    assert_eq!(python["shared_bytes"], python["closure_bytes"]);
}

#[test]
fn analyze_reads_stdin() {
    let file = fs::File::open(fixture("diamond.json")).unwrap();
    let text = stdout(command(&["analyze", "--input", "-"]).stdin(Stdio::from(file)));
    assert!(
        text.starts_with("app-env-1.0: 14.7 KiB in 5 store paths"),
        "{text}"
    );
}

#[test]
fn analyze_writes_an_svg() {
    let out = scratch("svg").join("out.svg");
    let file = fixture("generation-41.json");
    stdout(&mut command(&[
        "analyze",
        &file,
        "--top",
        "5",
        "--svg",
        out.to_str().unwrap(),
    ]));
    let svg = fs::read_to_string(out).unwrap();
    assert!(svg.starts_with("<svg xmlns="));
    assert_eq!(svg.matches("<g><title>").count(), 5);
    assert!(svg.contains("texlive-2025"));
    // Self-contained: the namespace is the only URL.
    assert_eq!(svg.matches("http").count(), 1);
}

#[test]
fn diff_adds_up_and_classifies() {
    let (old, new) = (fixture("generation-41.json"), fixture("generation-42.json"));
    let result = json(&["diff", &old, &new, "--json"]);
    let changes = result["changes"].as_array().unwrap();
    let status = |name: &str| {
        let change = changes.iter().find(|c| c["name"] == name);
        change.map(|c| c["status"].as_str().unwrap())
    };
    assert_eq!(status("texlive"), Some("removed"));
    assert_eq!(status("ollama"), Some("added"));
    assert_eq!(status("nodejs"), Some("grew"));
    assert_eq!(status("openssl"), Some("rebuilt"));
    assert_eq!(status("ripgrep"), None);
    let sum: i64 = changes
        .iter()
        .map(|c| c["delta_bytes"].as_i64().unwrap())
        .sum();
    assert_eq!(result["delta_bytes"], sum);

    let text = stdout(&mut command(&["diff", &old, &new]));
    assert!(text.contains("nodejs 22.20.0 -> 24.11.0"), "{text}");
    assert!(
        text.contains("17 packages rebuilt without a size change"),
        "{text}"
    );
    assert!(!text.contains("openssl"), "{text}");
    let top = stdout(&mut command(&["diff", &old, &new, "--top", "1"]));
    assert!(top.contains("3 more not shown"), "{top}");
    assert!(stdout(&mut command(&["diff", &old, &old])).contains("no changes"));
}

#[test]
fn why_finds_the_shortest_chain() {
    let file = fixture("generation-41.json");
    let from_root = stdout(&mut command(&["why", &file, "x265"]));
    let expected = "
  darwin-system-25.11.a1b2c3d
  └─ activation-user
     └─ home-manager-generation
        └─ home-manager-path
           └─ ffmpeg-7.1.1-bin
              └─ ffmpeg-7.1.1-lib
                 └─ x265-4.1
";
    assert!(from_root.ends_with(expected), "{from_root}");

    let result = json(&["why", "yt-dlp", "x265", "--input", &file, "--json"]);
    assert_eq!(result[0]["chains"][0].as_array().unwrap().len(), 4);
}

#[test]
fn why_counts_chains_beyond_the_limit() {
    let file = fixture("diamond.json");
    let result = json(&["why", &file, "base", "--limit", "1", "--json"]);
    assert_eq!(result[0]["chain_count"], 2);
    assert_eq!(result[0]["chains"].as_array().unwrap().len(), 1);
}

#[test]
fn errors_are_explained() {
    let file = fixture("generation-41.json");
    let missing = failure(&mut command(&["why", &file, "ffmpg"]));
    assert!(
        missing.contains("no store path matches `ffmpg`"),
        "{missing}"
    );
    let unreachable = failure(&mut command(&["why", "ripgrep", "x265", "--input", &file]));
    assert!(
        unreachable.contains("x265 is not in the closure of ripgrep"),
        "{unreachable}"
    );
    let no_nix = failure(command(&["analyze"]).env("PATH", ""));
    assert!(no_nix.contains("is Nix installed"), "{no_nix}");
}

/// Stands in for `nix`, so ingestion is tested on machines without it.
#[cfg(unix)]
mod fake_nix {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    fn install(test: &str, script: &str) -> PathBuf {
        let dir = scratch(test);
        let nix = dir.join("nix");
        fs::write(&nix, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(&nix, fs::Permissions::from_mode(0o755)).unwrap();
        dir
    }

    fn path(dir: &std::path::Path) -> String {
        format!("{}:/usr/bin:/bin", dir.display())
    }

    #[test]
    fn queries_the_running_system_by_default() {
        let script = format!(
            r#"[ "$*" = "--extra-experimental-features nix-command flakes path-info -r -S --json /run/current-system" ] || exit 9
cat '{}'"#,
            fixture("generation-41.json")
        );
        let dir = install("fake-nix-default", &script);
        let text = stdout(command(&["analyze"]).env("PATH", path(&dir)));
        assert!(text.starts_with("darwin-system-25.11.a1b2c3d"), "{text}");
    }

    #[test]
    fn retries_when_nix_demands_a_json_format() {
        let script = format!(
            r#"case "$*" in *"--json-format 2"*) cat '{}';; *) echo "--json-format is required" >&2; exit 1;; esac"#,
            fixture("diamond.json")
        );
        let dir = install("fake-nix-format", &script);
        let text = stdout(command(&["analyze", "nixpkgs#x"]).env("PATH", path(&dir)));
        assert!(text.starts_with("app-env-1.0"), "{text}");
    }

    #[test]
    fn passes_on_nix_errors() {
        let dir = install("fake-nix-error", "echo 'path is not valid' >&2; exit 1");
        let error = failure(command(&["analyze", "/nix/store/x"]).env("PATH", path(&dir)));
        assert!(error.contains("path is not valid"), "{error}");
    }
}
