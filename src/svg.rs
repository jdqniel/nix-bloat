//! A self-contained SVG bar chart of the most expensive packages.

use std::fmt::Write;

use crate::{
    name::store_name,
    packages::{Analysis, Package},
    report::human,
};

const WIDTH: f64 = 900.0;
const MARGIN: f64 = 24.0;
const LABEL_WIDTH: f64 = 210.0;
/// Room for the value after the longest bar.
const VALUE_WIDTH: f64 = 80.0;
const PLOT_X: f64 = MARGIN + LABEL_WIDTH;
const PLOT_WIDTH: f64 = WIDTH - PLOT_X - VALUE_WIDTH - MARGIN;
const PLOT_Y: f64 = 104.0;
const ROW: f64 = 28.0;
const BAR: f64 = 16.0;
const GAP: f64 = 2.0;
const RADIUS: f64 = 4.0;
const MAX_LABEL_CHARS: usize = 28;

const STYLE: &str = "\
text{font:13px system-ui,-apple-system,'Segoe UI',sans-serif;fill:#191919}\
.title{font-size:17px;font-weight:600}\
.muted{fill:#666}\
.tick{font-size:11px;fill:#666}\
.surface{fill:#fff}\
.grid{stroke:#e7e7e7}\
.unique{fill:#257de0}\
.shared{fill:#c3c8cf}\
@media(prefers-color-scheme:dark){\
text{fill:#efefef}\
.muted,.tick{fill:#9c9c9c}\
.surface{fill:#191919}\
.grid{stroke:#303030}\
.unique{fill:#338ced}\
.shared{fill:#5a6068}}";

/// Renders one stacked bar per package: unique bytes, then shared bytes. The
/// number after each bar is the metric the analysis is sorted by.
pub fn render(analysis: &Analysis) -> String {
    let packages = &analysis.packages;
    let largest = packages.iter().map(|p| p.closure_bytes).max().unwrap_or(0);
    let step = tick_step(largest);
    let scale = |bytes: u64| bytes as f64 / largest.max(1) as f64 * PLOT_WIDTH;
    let plot_bottom = PLOT_Y + ROW * packages.len() as f64;
    let height = plot_bottom + 40.0;
    let title = match analysis.roots.as_slice() {
        [root] => store_name(root).to_owned(),
        roots => format!("{} roots", roots.len()),
    };
    let title = escape(&title);

    let mut svg = String::new();
    let mut line = |text: String| {
        svg.push_str(&text);
        svg.push('\n');
    };
    line(format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {WIDTH} {height}" width="{WIDTH}" height="{height}" role="img" aria-label="Largest packages in {title}">"#
    ));
    line(format!("<style>{STYLE}</style>"));
    line(format!(
        r#"<rect class="surface" width="{WIDTH}" height="{height}"/>"#
    ));
    line(format!(
        r#"<text class="title" x="{MARGIN}" y="34">Largest packages in {title}</text>"#
    ));
    line(format!(
        r#"<text class="muted" x="{MARGIN}" y="55">{} in total. Bars show closure size; labels show {} size.</text>"#,
        human(analysis.total_bytes),
        match analysis.sort {
            crate::packages::SortKey::Unique => "unique",
            crate::packages::SortKey::Closure => "closure",
            crate::packages::SortKey::Nar => "NAR",
        }
    ));
    line(format!(
        r#"<rect class="unique" x="{MARGIN}" y="71" width="12" height="12" rx="2"/><text x="42" y="82">Unique: freed if removed</text>"#
    ));
    line(r#"<rect class="shared" x="214" y="71" width="12" height="12" rx="2"/><text x="232" y="82">Shared: kept by something else</text>"#.to_owned());

    for tick in (0..=largest).step_by(usize::try_from(step).unwrap_or(usize::MAX)) {
        let x = PLOT_X + scale(tick);
        line(format!(
            r#"<line class="grid" x1="{x:.1}" x2="{x:.1}" y1="{PLOT_Y}" y2="{plot_bottom}"/><text class="tick" text-anchor="middle" x="{x:.1}" y="{:.1}">{}</text>"#,
            plot_bottom + 18.0,
            human(tick).replace(".0 ", " "),
        ));
    }
    for (row, package) in packages.iter().enumerate() {
        let y = PLOT_Y + ROW * row as f64;
        line(bar(
            package,
            y,
            scale(package.unique_bytes),
            scale(package.closure_bytes),
        ));
        line(format!(
            r#"<text text-anchor="end" x="{:.1}" y="{:.1}">{}</text><text x="{:.1}" y="{:.1}">{}</text>"#,
            PLOT_X - 10.0,
            y + 18.5,
            escape(&shorten(&package.name)),
            PLOT_X + scale(package.closure_bytes) + 8.0,
            y + 18.5,
            human(analysis.sort.bytes(package)),
        ));
    }
    line("</svg>".to_owned());
    svg
}

fn bar(package: &Package, y: f64, unique: f64, total: f64) -> String {
    let y = y + (ROW - BAR) / 2.0;
    let mut group = format!(
        "<g><title>{}: {} unique, {} shared, {} closure</title>",
        escape(&package.name),
        human(package.unique_bytes),
        human(package.shared_bytes),
        human(package.closure_bytes),
    );
    let has_shared = package.shared_bytes > 0;
    if package.unique_bytes > 0 {
        group.push_str(&segment("unique", PLOT_X, y, unique, !has_shared));
    }
    if has_shared {
        let gap = if package.unique_bytes > 0 { GAP } else { 0.0 };
        let start = (unique + gap).min(total);
        group.push_str(&segment("shared", PLOT_X + start, y, total - start, true));
    }
    group.push_str("</g>");
    group
}

/// A bar segment, square at the start and rounded at the end of the stack.
fn segment(class: &str, x: f64, y: f64, width: f64, is_last: bool) -> String {
    let r = if is_last { RADIUS.min(width) } else { 0.0 };
    let mut path = String::new();
    let _ = write!(
        path,
        r#"<path class="{class}" d="M{x:.1} {y:.1}h{:.1}a{r:.1} {r:.1} 0 0 1 {r:.1} {r:.1}v{:.1}a{r:.1} {r:.1} 0 0 1 -{r:.1} {r:.1}h-{:.1}z"/>"#,
        width - r,
        BAR - 2.0 * r,
        width - r,
    );
    path
}

/// The smallest round step that needs at most five intervals.
fn tick_step(largest: u64) -> u64 {
    let mut unit = 1u64;
    loop {
        for factor in [1, 2, 5, 10, 20, 50, 100, 200, 500] {
            let step = unit.saturating_mul(factor);
            if step.saturating_mul(5) >= largest {
                return step;
            }
        }
        unit = unit.saturating_mul(1024);
    }
}

fn shorten(name: &str) -> String {
    if name.chars().count() <= MAX_LABEL_CHARS {
        return name.to_owned();
    }
    let kept: String = name.chars().take(MAX_LABEL_CHARS - 1).collect();
    format!("{kept}…")
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packages::SortKey;

    fn analysis(packages: Vec<Package>) -> Analysis {
        Analysis {
            roots: vec!["<root> & co".into()],
            path_count: 1,
            total_bytes: 100,
            package_count: packages.len(),
            sort: SortKey::Unique,
            packages,
        }
    }

    fn package(name: &str, unique_bytes: u64, shared_bytes: u64) -> Package {
        Package {
            name: name.into(),
            paths: vec![],
            nar_bytes: unique_bytes,
            closure_bytes: unique_bytes + shared_bytes,
            unique_bytes,
            shared_bytes,
        }
    }

    #[test]
    fn draws_only_segments_that_have_bytes() {
        let svg = render(&analysis(vec![
            package("both", 60, 40),
            package("only-unique", 50, 0),
            package("only-shared", 0, 50),
        ]));
        assert_eq!(svg.matches(r#"<path class="unique""#).count(), 2);
        assert_eq!(svg.matches(r#"<path class="shared""#).count(), 2);
    }

    #[test]
    fn escapes_markup() {
        let svg = render(&analysis(vec![package("a<b>&\"c\"", 1, 0)]));
        assert!(svg.contains("a&lt;b&gt;&amp;&quot;c&quot;"));
        assert!(svg.contains("&lt;root&gt; &amp; co"));
        assert!(!svg.contains("a<b>"));
    }

    #[test]
    fn renders_without_packages() {
        assert!(render(&analysis(vec![])).ends_with("</svg>\n"));
    }

    #[test]
    fn ticks_are_round_and_few() {
        assert_eq!(tick_step(0), 1);
        assert_eq!(tick_step(100), 20);
        assert_eq!(tick_step(3 << 30), 1 << 30);
        assert_eq!(tick_step(400 << 20), 100 << 20);
    }

    #[test]
    fn shortens_long_names() {
        assert_eq!(shorten("short"), "short");
        assert_eq!(shorten(&"x".repeat(50)).chars().count(), MAX_LABEL_CHARS);
    }
}
