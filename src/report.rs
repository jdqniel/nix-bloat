//! Plain-text rendering of results.

use std::io::{self, Write};

use crate::{
    diff::{Diff, Side, Status},
    name::store_name,
    packages::{Analysis, Why},
};

const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];

/// Formats bytes in binary units, like `1.4 GiB`.
pub fn human(bytes: u64) -> String {
    let mut value = bytes as f64;
    let mut unit = 0;
    // 1023.95 would print as 1024.0.
    while value >= 1023.95 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

fn human_delta(bytes: i64) -> String {
    let sign = match bytes {
        0 => "",
        1.. => "+",
        _ => "-",
    };
    format!("{sign}{}", human(bytes.unsigned_abs()))
}

fn plural(count: usize, noun: &str) -> String {
    let s = if count == 1 { "" } else { "s" };
    format!("{count} {noun}{s}")
}

fn title(roots: &[String]) -> String {
    match roots {
        [root] => store_name(root).to_owned(),
        _ => plural(roots.len(), "root"),
    }
}

#[derive(Clone, Copy)]
enum Align {
    Left,
    Right,
}

fn table<const N: usize>(
    out: &mut impl Write,
    rows: &[[String; N]],
    align: [Align; N],
) -> io::Result<()> {
    let widths: [usize; N] = std::array::from_fn(|col| {
        rows.iter()
            .map(|r| r[col].chars().count())
            .max()
            .unwrap_or(0)
    });
    for row in rows {
        let cells: Vec<_> = row
            .iter()
            .zip(widths)
            .zip(align)
            .map(|((cell, w), align)| match align {
                Align::Left => format!("{cell:<w$}"),
                Align::Right => format!("{cell:>w$}"),
            })
            .collect();
        writeln!(out, "{}", cells.join("  ").trim_end())?;
    }
    Ok(())
}

pub fn analysis(out: &mut impl Write, analysis: &Analysis) -> io::Result<()> {
    writeln!(
        out,
        "{}: {} in {}, {}\n",
        title(&analysis.roots),
        human(analysis.total_bytes),
        plural(analysis.path_count, "store path"),
        plural(analysis.package_count, "top-level package"),
    )?;
    let header = ["PACKAGE", "UNIQUE", "SHARED", "CLOSURE", "NAR"].map(String::from);
    let rows = analysis.packages.iter().map(|p| {
        [
            p.name.clone(),
            human(p.unique_bytes),
            human(p.shared_bytes),
            human(p.closure_bytes),
            human(p.nar_bytes),
        ]
    });
    table(
        out,
        &std::iter::once(header).chain(rows).collect::<Vec<_>>(),
        [
            Align::Left,
            Align::Right,
            Align::Right,
            Align::Right,
            Align::Right,
        ],
    )?;
    omitted(out, analysis.package_count - analysis.packages.len())
}

fn omitted(out: &mut impl Write, count: usize) -> io::Result<()> {
    if count > 0 {
        writeln!(out, "\n{count} more not shown; raise --top to see them")?;
    }
    Ok(())
}

pub fn diff(out: &mut impl Write, diff: &Diff) -> io::Result<()> {
    writeln!(
        out,
        "{} -> {} ({}), {} -> {}\n",
        human(diff.old_bytes),
        human(diff.new_bytes),
        human_delta(diff.delta_bytes),
        diff.old_path_count,
        plural(diff.new_path_count, "store path"),
    )?;
    if diff.change_count == 0 {
        return writeln!(out, "no changes");
    }
    let resized: Vec<_> = diff
        .changes
        .iter()
        .filter(|c| c.status != Status::Rebuilt)
        .collect();
    if !resized.is_empty() {
        let mut rows = vec![["DELTA", "OLD", "NEW", "STATUS", "PACKAGE"].map(String::from)];
        rows.extend(resized.iter().map(|c| {
            [
                human_delta(c.delta_bytes),
                human(c.old.bytes),
                human(c.new.bytes),
                status(c.status).to_owned(),
                format!("{}{}", c.name, versions(&c.old, &c.new)),
            ]
        }));
        table(
            out,
            &rows,
            [
                Align::Right,
                Align::Right,
                Align::Right,
                Align::Left,
                Align::Left,
            ],
        )?;
    }
    if diff.rebuilt_count > 0 {
        writeln!(
            out,
            "\n{} rebuilt without a size change",
            plural(diff.rebuilt_count, "package")
        )?;
    }
    omitted(out, diff.change_count - diff.rebuilt_count - resized.len())
}

fn status(status: Status) -> &'static str {
    match status {
        Status::Added => "added",
        Status::Removed => "removed",
        Status::Grew => "grew",
        Status::Shrank => "shrank",
        Status::Rebuilt => "rebuilt",
    }
}

fn versions(old: &Side, new: &Side) -> String {
    let join = |side: &Side| side.versions.iter().cloned().collect::<Vec<_>>().join(", ");
    match (join(old), join(new)) {
        (old, new) if old.is_empty() && new.is_empty() => String::new(),
        (old, new) if old == new || old.is_empty() => format!(" {new}"),
        (old, new) if new.is_empty() => format!(" {old}"),
        (old, new) => format!(" {old} -> {new}"),
    }
}

pub fn why(out: &mut impl Write, results: &[Why]) -> io::Result<()> {
    for (i, result) in results.iter().enumerate() {
        if i > 0 {
            writeln!(out)?;
        }
        writeln!(out, "{}", result.target)?;
        let steps = result.chains.first().map_or(0, |chain| chain.len() - 1);
        writeln!(
            out,
            "{} of {} from {}, {} shown",
            plural(
                usize::try_from(result.chain_count).unwrap_or(usize::MAX),
                "shortest chain"
            ),
            plural(steps, "step"),
            store_name(&result.root),
            result.chains.len(),
        )?;
        for chain in &result.chains {
            writeln!(out)?;
            for (depth, path) in chain.iter().enumerate() {
                match depth {
                    0 => writeln!(out, "  {}", store_name(path))?,
                    _ => writeln!(out, "  {}└─ {}", "   ".repeat(depth - 1), store_name(path))?,
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_sizes() {
        assert_eq!(human(0), "0 B");
        assert_eq!(human(1023), "1023 B");
        assert_eq!(human(1024), "1.0 KiB");
        assert_eq!(human(1024 * 1024 - 1), "1.0 MiB");
        assert_eq!(human(1_503_238_554), "1.4 GiB");
        assert_eq!(human_delta(-2048), "-2.0 KiB");
        assert_eq!(human_delta(2048), "+2.0 KiB");
        assert_eq!(human_delta(0), "0 B");
    }
}
