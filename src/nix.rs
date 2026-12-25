//! Ingestion: runs `nix path-info` or reads its saved output.

use std::{
    fs, io,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use serde::Deserialize;
use serde_json::Value;

use crate::{Error, Result, graph::ClosureGraph};

const DEFAULT_STORE_DIR: &str = "/nix/store";

/// One store object as reported by `nix path-info`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PathRecord {
    #[serde(default)]
    pub path: String,
    pub nar_size: u64,
    pub references: Vec<String>,
    #[serde(default)]
    pub deriver: Option<String>,
    #[serde(default)]
    pub closure_size: Option<u64>,
}

/// Where a closure graph comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// A store path, symlink or flake reference to query with Nix.
    Installable(String),
    /// Saved `nix path-info -r -S --json` output; `-` is stdin.
    File(PathBuf),
}

impl Source {
    /// Treats an existing `.json` file outside the store as a saved graph and
    /// everything else as an installable.
    pub fn detect(arg: &str) -> Self {
        let path = Path::new(arg);
        let is_saved_graph = path.extension().is_some_and(|ext| ext == "json")
            && fs::canonicalize(path)
                .is_ok_and(|real| real.is_file() && !real.starts_with(DEFAULT_STORE_DIR));
        if is_saved_graph {
            Self::File(path.to_owned())
        } else {
            Self::Installable(arg.to_owned())
        }
    }

    pub fn load(&self) -> Result<ClosureGraph> {
        let json = match self {
            Self::Installable(installable) => query(installable)?,
            Self::File(path) => read(path)?,
        };
        ClosureGraph::new(parse(&json)?)
    }
}

fn read(path: &Path) -> Result<Vec<u8>> {
    let bytes = if path == Path::new("-") {
        let mut buffer = Vec::new();
        io::Read::read_to_end(&mut io::stdin().lock(), &mut buffer).map(|_| buffer)
    } else {
        fs::read(path)
    };
    bytes.map_err(|source| Error::Read {
        path: path.to_owned(),
        source,
    })
}

fn query(installable: &str) -> Result<Vec<u8>> {
    let mut output = path_info(installable, &[])?;
    // Nix 2.33 deprecated `--json` without an explicit format and plans to
    // reject it; older versions do not know the flag.
    if !output.status.success() && stderr(&output).contains("json-format") {
        output = path_info(installable, &["--json-format", "2"])?;
    }
    if !output.status.success() {
        return Err(Error::NixFailed {
            installable: installable.to_owned(),
            stderr: stderr(&output),
        });
    }
    Ok(output.stdout)
}

fn path_info(installable: &str, format: &[&str]) -> Result<Output> {
    Command::new("nix")
        .args(["--extra-experimental-features", "nix-command flakes"])
        .args(["path-info", "-r", "-S", "--json"])
        .args(format)
        .arg(installable)
        .output()
        .map_err(Error::NixUnavailable)
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).trim().to_owned()
}

/// Parses every layout `nix path-info --json` has used:
///
/// - an array of objects with a `path` field (Nix before 2.19, Lix);
/// - an object keyed by store path (format 1);
/// - `{ version, storeDir, info }` keyed by base name (formats 2 and 3).
pub fn parse(json: &[u8]) -> Result<Vec<PathRecord>> {
    match serde_json::from_slice(json)? {
        Value::Array(entries) => entries.into_iter().map(parse_listed).collect(),
        Value::Object(mut top) => {
            let store_dir = match top.remove("storeDir") {
                Some(Value::String(dir)) => dir,
                _ => DEFAULT_STORE_DIR.to_owned(),
            };
            top.remove("version");
            let info = match top.remove("info") {
                Some(Value::Object(info)) => info,
                Some(_) => return Err(Error::Format("`info` is not an object".into())),
                None => top,
            };
            info.into_iter()
                .map(|(path, entry)| parse_keyed(&store_dir, &path, entry))
                .collect()
        }
        _ => Err(Error::Format("expected an object or an array".into())),
    }
}

fn parse_listed(entry: Value) -> Result<PathRecord> {
    let Some(path) = entry.get("path").and_then(Value::as_str).map(str::to_owned) else {
        return Err(Error::Format("array entry without a `path`".into()));
    };
    if entry.get("valid") == Some(&Value::Bool(false)) {
        return Err(Error::InvalidPath(path));
    }
    Ok(serde_json::from_value(entry)?)
}

fn parse_keyed(store_dir: &str, path: &str, entry: Value) -> Result<PathRecord> {
    let path = absolute(store_dir, path);
    if entry.is_null() {
        return Err(Error::InvalidPath(path));
    }
    let mut record: PathRecord = serde_json::from_value(entry)?;
    for reference in &mut record.references {
        *reference = absolute(store_dir, reference);
    }
    record.path = path;
    Ok(record)
}

fn absolute(store_dir: &str, path: &str) -> String {
    if path.starts_with('/') {
        path.to_owned()
    } else {
        format!("{store_dir}/{path}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "/nix/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-a-1.0";
    const B: &str = "/nix/store/bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb-b-1.0";

    fn summary(json: &str) -> Vec<(String, u64, Vec<String>)> {
        parse(json.as_bytes())
            .unwrap()
            .into_iter()
            .map(|r| (r.path, r.nar_size, r.references))
            .collect()
    }

    #[test]
    fn all_layouts_parse_to_the_same_records() {
        let base = |path: &str| path["/nix/store/".len()..].to_owned();
        let expected = vec![
            (A.to_owned(), 10, vec![B.to_owned()]),
            (B.to_owned(), 5, vec![]),
        ];

        let array = format!(
            r#"[{{"path":"{A}","narSize":10,"references":["{B}"],"valid":true}},
                {{"path":"{B}","narSize":5,"references":[]}}]"#
        );
        let v1 = format!(
            r#"{{"{A}":{{"narSize":10,"references":["{B}"],"deriver":null}},
                "{B}":{{"narSize":5,"references":[]}}}}"#
        );
        let v2 = format!(
            r#"{{"version":2,"storeDir":"/nix/store","info":{{
                "{}":{{"version":2,"narSize":10,"references":["{}"]}},
                "{}":{{"version":2,"narSize":5,"references":[]}}}}}}"#,
            base(A),
            base(B),
            base(B)
        );
        assert_eq!(summary(&array), expected);
        assert_eq!(summary(&v1), expected);
        assert_eq!(summary(&v2), expected);
    }

    #[test]
    fn honours_a_custom_store_dir() {
        let json =
            r#"{"version":2,"storeDir":"/opt/store","info":{"x-a":{"narSize":1,"references":[]}}}"#;
        assert_eq!(parse(json.as_bytes()).unwrap()[0].path, "/opt/store/x-a");
    }

    #[test]
    fn rejects_paths_that_are_not_in_the_store() {
        let v1 = format!(r#"{{"{A}":null}}"#);
        let array = format!(r#"[{{"path":"{A}","valid":false}}]"#);
        for json in [v1, array] {
            assert!(matches!(parse(json.as_bytes()), Err(Error::InvalidPath(p)) if p == A));
        }
    }

    #[test]
    fn rejects_unknown_layouts() {
        assert!(matches!(parse(b"42"), Err(Error::Format(_))));
        assert!(matches!(parse(b"[{}]"), Err(Error::Format(_))));
        assert!(matches!(parse(b"{"), Err(Error::Json(_))));
    }

    #[test]
    fn unknown_files_are_installables() {
        assert_eq!(
            Source::detect("missing.json"),
            Source::Installable("missing.json".into())
        );
        assert_eq!(
            Source::detect("nixpkgs#hello"),
            Source::Installable("nixpkgs#hello".into())
        );
    }
}
