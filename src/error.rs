use std::{io, path::PathBuf};

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(
        "cannot run `nix`: {0} (is Nix installed and on PATH? use --input to read a saved graph)"
    )]
    NixUnavailable(#[source] io::Error),
    #[error("`nix path-info` failed for `{installable}`:\n{stderr}")]
    NixFailed { installable: String, stderr: String },
    #[error("cannot read {}: {source}", path.display())]
    Read { path: PathBuf, source: io::Error },
    #[error("cannot write {}: {source}", path.display())]
    Write { path: PathBuf, source: io::Error },
    #[error("invalid `nix path-info` JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("unsupported `nix path-info` JSON: {0}")]
    Format(String),
    #[error("{0} is not a valid path in the store; build it first")]
    InvalidPath(String),
    #[error("the closure is empty")]
    EmptyClosure,
    #[error("{0} is listed twice")]
    DuplicatePath(String),
    #[error(
        "incomplete closure: {from} references {to}, which is missing (was it exported with `nix path-info -r`?)"
    )]
    MissingReference { from: String, to: String },
    #[error("reference cycle: {0} is not reachable from any root")]
    Cycle(String),
    #[error(
        "inconsistent closure: Nix reports {expected} bytes for {path}, the graph adds up to {actual}"
    )]
    SizeMismatch {
        path: String,
        expected: u64,
        actual: u64,
    },
    #[error("no store path matches `{query}`{hint}")]
    NoMatch { query: String, hint: String },
    #[error("{target} is not in the closure of {root}")]
    Unreachable { root: String, target: String },
    #[error(transparent)]
    Output(#[from] io::Error),
}
