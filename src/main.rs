use std::{
    fs,
    io::{self, Write},
    num::NonZeroUsize,
    path::PathBuf,
    process::ExitCode,
};

use clap::{Args, Parser, Subcommand};
use nix_bloat::{
    Error, Result, diff,
    nix::Source,
    packages::{self, SortKey},
    report, svg,
};
use serde::Serialize;

const DEFAULT_TOP: usize = 20;

/// Find out which packages bloat a Nix closure, and how much space removing
/// each one really frees.
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Rank the top-level packages of a closure by size
    Analyze(Analyze),
    /// Compare two closures
    Diff(Diff),
    /// Show the shortest dependency chains from a root to a store path
    Why(Why),
}

#[derive(Args)]
struct Analyze {
    /// Store path, flake reference or saved .json graph
    #[arg(default_value = "/run/current-system")]
    path: String,
    /// Read saved `nix path-info -r -S --json` output; `-` is stdin
    #[arg(long, value_name = "FILE", conflicts_with = "path")]
    input: Option<PathBuf>,
    /// Size to rank packages by
    #[arg(long, value_enum, default_value_t)]
    sort: SortKey,
    /// Also look inside this environment, such as a custom buildEnv
    #[arg(long, value_name = "NAME")]
    expand: Vec<String>,
    /// Write a bar chart of the listed packages
    #[arg(long, value_name = "FILE")]
    svg: Option<PathBuf>,
    #[command(flatten)]
    output: Output,
}

#[derive(Args)]
struct Diff {
    /// Old store path, flake reference or saved .json graph
    old: String,
    /// New store path, flake reference or saved .json graph
    new: String,
    #[command(flatten)]
    output: Output,
}

#[derive(Args)]
struct Why {
    /// Store path, flake reference or saved .json graph; with --input, a
    /// package in that graph
    root: String,
    /// Package name, name with version, hash or store path
    target: String,
    /// Read saved `nix path-info -r -S --json` output; `-` is stdin
    #[arg(long, value_name = "FILE")]
    input: Option<PathBuf>,
    /// Maximum number of chains to show per target
    #[arg(long, value_name = "N", default_value = "3")]
    limit: NonZeroUsize,
    /// Print JSON
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
struct Output {
    /// Number of rows [default: 20, or all with --json]
    #[arg(long, value_name = "N")]
    top: Option<usize>,
    /// Print JSON with sizes in bytes
    #[arg(long)]
    json: bool,
}

impl Output {
    fn truncate<T>(&self, rows: &mut Vec<T>) {
        match self.top {
            Some(top) => rows.truncate(top),
            None if self.json => {}
            None => rows.truncate(DEFAULT_TOP),
        }
    }
}

fn main() -> ExitCode {
    match run(Cli::parse().command, &mut io::stdout().lock()) {
        Ok(()) => ExitCode::SUCCESS,
        // The reader, such as `head`, has seen enough.
        Err(Error::Output(error)) if error.kind() == io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(command: Command, out: &mut impl Write) -> Result<()> {
    match command {
        Command::Analyze(args) => analyze(args, out),
        Command::Diff(args) => compare(args, out),
        Command::Why(args) => why(args, out),
    }
}

fn analyze(args: Analyze, out: &mut impl Write) -> Result<()> {
    let source = args
        .input
        .map_or_else(|| Source::detect(&args.path), Source::File);
    let mut analysis = packages::analyze(&source.load()?, args.sort, &args.expand)?;
    args.output.truncate(&mut analysis.packages);
    if let Some(path) = args.svg {
        fs::write(&path, svg::render(&analysis)).map_err(|source| Error::Write { path, source })?;
    }
    if args.output.json {
        write_json(out, &analysis)
    } else {
        Ok(report::analysis(out, &analysis)?)
    }
}

fn compare(args: Diff, out: &mut impl Write) -> Result<()> {
    let old = Source::detect(&args.old).load()?;
    let new = Source::detect(&args.new).load()?;
    let mut diff = diff::diff(&old, &new);
    args.output.truncate(&mut diff.changes);
    if args.output.json {
        write_json(out, &diff)
    } else {
        Ok(report::diff(out, &diff)?)
    }
}

fn why(args: Why, out: &mut impl Write) -> Result<()> {
    let (graph, root) = match args.input {
        Some(file) => (Source::File(file).load()?, Some(args.root.as_str())),
        None => (Source::detect(&args.root).load()?, None),
    };
    let results = packages::why(&graph, root, &args.target, args.limit.get())?;
    if args.json {
        write_json(out, &results)
    } else {
        Ok(report::why(out, &results)?)
    }
}

fn write_json(out: &mut impl Write, value: &impl Serialize) -> Result<()> {
    let json = serde_json::to_string_pretty(value)?;
    Ok(writeln!(out, "{json}")?)
}
