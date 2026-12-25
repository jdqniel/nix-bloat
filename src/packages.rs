//! Top-level packages of a closure and what each one costs.

use std::collections::BTreeMap;

use clap::ValueEnum;
use serde::Serialize;

use crate::{
    Error, Result,
    graph::{ClosureGraph, NodeId, dominated_weight},
    name,
};

/// Names of the glue derivations that NixOS, nix-darwin and Home Manager put
/// between a system and the packages the user asked for.
const GLUE_NAMES: [&str; 13] = [
    "Applications",
    "etc",
    "home-manager-applications",
    "home-manager-files",
    "home-manager-fonts",
    "home-manager-generation",
    "home-manager-path",
    "launchd",
    "system-applications",
    "system-path",
    "system-units",
    "user-environment",
    "user-units",
];
const GLUE_PREFIXES: [&str; 6] = [
    "activation-",
    "darwin-system-",
    "etc-",
    "hm_",
    "nixos-system-",
    "unit-",
];
const GLUE_SUFFIXES: [&str; 1] = [".plist"];

fn is_glue(name: &str) -> bool {
    GLUE_NAMES.contains(&name)
        || GLUE_PREFIXES.iter().any(|p| name.starts_with(p))
        || GLUE_SUFFIXES.iter().any(|s| name.ends_with(s))
}

/// A package the system asks for directly. Outputs of the same derivation
/// count as one package, because they come and go together.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Package {
    pub name: String,
    pub paths: Vec<String>,
    /// Size of the package's own outputs.
    pub nar_bytes: u64,
    /// Size of everything the package reaches.
    pub closure_bytes: u64,
    /// Size of what disappears if only this package is removed.
    pub unique_bytes: u64,
    /// The part of the closure that something else keeps alive.
    pub shared_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum SortKey {
    /// Bytes freed by removing the package
    #[default]
    Unique,
    /// Everything the package reaches
    Closure,
    /// The package's own files
    Nar,
}

impl SortKey {
    pub fn bytes(self, package: &Package) -> u64 {
        match self {
            Self::Unique => package.unique_bytes,
            Self::Closure => package.closure_bytes,
            Self::Nar => package.nar_bytes,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Analysis {
    pub roots: Vec<String>,
    pub path_count: usize,
    pub total_bytes: u64,
    pub package_count: usize,
    pub sort: SortKey,
    /// Sorted by `sort`, largest first.
    pub packages: Vec<Package>,
}

/// Computes the cost of every top-level package.
///
/// `expand` names extra glue derivations, such as a custom `buildEnv`, whose
/// references should be treated as packages.
pub fn analyze(graph: &ClosureGraph, sort: SortKey, expand: &[String]) -> Result<Analysis> {
    let mut extra_glue = Vec::new();
    for query in expand {
        extra_glue.extend(graph.find(query)?);
    }
    let layout = Layout::new(graph, &extra_glue);
    let unique = layout.unique_sizes(graph);

    let mut packages: Vec<_> = layout
        .packages
        .iter()
        .zip(unique)
        .map(|(members, unique_bytes)| {
            let closure_bytes = graph.closure_size(members);
            Package {
                name: display_name(graph, members),
                paths: members
                    .iter()
                    .map(|&id| graph.node(id).path.clone())
                    .collect(),
                nar_bytes: members.iter().map(|&id| graph.node(id).nar_size).sum(),
                closure_bytes,
                unique_bytes,
                shared_bytes: closure_bytes - unique_bytes,
            }
        })
        .collect();
    packages.sort_by(|a, b| {
        let key = |p| (sort.bytes(p), p.unique_bytes, p.closure_bytes);
        key(b).cmp(&key(a)).then_with(|| a.paths.cmp(&b.paths))
    });

    Ok(Analysis {
        roots: graph
            .roots()
            .iter()
            .map(|&id| graph.node(id).path.clone())
            .collect(),
        path_count: graph.nodes().len(),
        total_bytes: graph.total_size(),
        package_count: packages.len(),
        sort,
        packages,
    })
}

fn display_name(graph: &ClosureGraph, members: &[NodeId]) -> String {
    members
        .iter()
        .map(|&id| name::without_output(graph.node(id).name()))
        .min_by_key(|name| name.len())
        .unwrap_or_default()
        .to_owned()
}

/// How the closure splits into glue and packages.
struct Layout {
    is_glue: Vec<bool>,
    package_of: Vec<Option<usize>>,
    /// Members of each package: the outputs that glue references directly.
    packages: Vec<Vec<NodeId>>,
}

impl Layout {
    fn new(graph: &ClosureGraph, extra_glue: &[NodeId]) -> Self {
        let roots = graph.roots();
        let expands = |id: NodeId| {
            roots == [id] || extra_glue.contains(&id) || is_glue(graph.node(id).name())
        };

        let mut glue = vec![false; graph.nodes().len()];
        let mut package_ids: BTreeMap<&str, Vec<NodeId>> = BTreeMap::new();
        let mut seen = vec![false; graph.nodes().len()];
        let mut stack = roots.to_vec();
        while let Some(id) = stack.pop() {
            if std::mem::replace(&mut seen[id], true) {
                continue;
            }
            let node = graph.node(id);
            if expands(id) {
                glue[id] = true;
                stack.extend(&node.references);
            } else {
                let key = node.deriver.as_deref().unwrap_or(&node.path);
                package_ids.entry(key).or_default().push(id);
            }
        }

        let mut packages: Vec<_> = package_ids.into_values().collect();
        let mut package_of = vec![None; graph.nodes().len()];
        for (package, members) in packages.iter_mut().enumerate() {
            members.sort_unstable();
            for &id in members.iter() {
                package_of[id] = Some(package);
            }
        }
        Self {
            is_glue: glue,
            package_of,
            packages,
        }
    }

    /// Bytes that become unreachable when each package is removed on its own.
    ///
    /// Removing a package cuts the glue's references to it, but not the
    /// references other packages hold. So every glue-to-package edge goes
    /// through a zero-size node standing for "this package is installed", and
    /// the answer is what that node dominates.
    fn unique_sizes(&self, graph: &ClosureGraph) -> Vec<u64> {
        let node_count = graph.nodes().len();
        let entry = node_count + self.packages.len();
        let installed = |id: NodeId| self.package_of[id].map_or(id, |p| node_count + p);

        let mut successors = Vec::with_capacity(entry + 1);
        for (id, node) in graph.nodes().iter().enumerate() {
            successors.push(if self.is_glue[id] {
                node.references.iter().map(|&to| installed(to)).collect()
            } else {
                node.references.clone()
            });
        }
        successors.extend(self.packages.iter().cloned());
        successors.push(graph.roots().iter().map(|&id| installed(id)).collect());

        let mut weights: Vec<_> = graph.nodes().iter().map(|n| n.nar_size).collect();
        weights.resize(entry + 1, 0);
        dominated_weight(&successors, entry, &weights)[node_count..entry].to_vec()
    }
}

/// Shortest chains from one root to one target.
#[derive(Debug, Clone, Serialize)]
pub struct Why {
    pub root: String,
    pub target: String,
    /// Number of distinct shortest chains.
    pub chain_count: u64,
    /// Store paths from root to target, at most as many as requested.
    pub chains: Vec<Vec<String>>,
}

/// Explains why each path matching `target` is in the closure of `root`,
/// which defaults to the roots of the graph.
pub fn why(
    graph: &ClosureGraph,
    root: Option<&str>,
    target: &str,
    limit: usize,
) -> Result<Vec<Why>> {
    let roots = match root {
        Some(query) => graph.find(query)?,
        None => graph.roots().to_vec(),
    };
    let targets = graph.find(target)?;
    let path = |id: NodeId| graph.node(id).path.clone();

    let mut found = Vec::new();
    for &root in &roots {
        for &target in &targets {
            if let Some(result) = graph.shortest_chains(root, target, limit) {
                found.push(Why {
                    root: path(root),
                    target: path(target),
                    chain_count: result.total,
                    chains: result
                        .chains
                        .iter()
                        .map(|chain| chain.iter().map(|&id| path(id)).collect())
                        .collect(),
                });
            }
        }
    }
    if found.is_empty() {
        return Err(Error::Unreachable {
            root: graph.node(roots[0]).name().to_owned(),
            target: target.to_owned(),
        });
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nix::PathRecord;

    fn path(name: &str) -> String {
        format!("/nix/store/{}-{name}", "0".repeat(32))
    }

    fn record(name: &str, nar_size: u64, references: &[&str]) -> PathRecord {
        PathRecord {
            path: path(name),
            nar_size,
            references: references.iter().map(|r| path(r)).collect(),
            deriver: None,
            closure_size: None,
        }
    }

    /// (name, unique, shared, closure) for each package, by unique size.
    fn costs(records: Vec<PathRecord>, expand: &[&str]) -> Vec<(String, u64, u64, u64)> {
        let graph = ClosureGraph::new(records).unwrap();
        let expand: Vec<_> = expand.iter().map(|&s| s.to_owned()).collect();
        analyze(&graph, SortKey::Unique, &expand)
            .unwrap()
            .packages
            .into_iter()
            .map(|p| (p.name, p.unique_bytes, p.shared_bytes, p.closure_bytes))
            .collect()
    }

    fn cost(name: &str, unique: u64, shared: u64) -> (String, u64, u64, u64) {
        (name.to_owned(), unique, shared, unique + shared)
    }

    #[test]
    fn a_diamond_base_belongs_to_nobody() {
        let records = vec![
            record("root", 1, &["left", "right"]),
            record("left", 10, &["base"]),
            record("right", 100, &["base", "private"]),
            record("private", 5, &["base"]),
            record("base", 1000, &[]),
        ];
        assert_eq!(
            costs(records, &[]),
            [cost("right", 105, 1000), cost("left", 10, 1000)]
        );
    }

    #[test]
    fn a_package_another_package_needs_frees_nothing() {
        let records = vec![
            record("root", 1, &["app", "tool"]),
            record("app", 10, &["tool"]),
            record("tool", 100, &["lib"]),
            record("lib", 1000, &[]),
        ];
        assert_eq!(
            costs(records, &[]),
            [cost("app", 10, 1100), cost("tool", 0, 1100)]
        );
    }

    #[test]
    fn glue_is_looked_through_and_counted_as_one_install() {
        let records = vec![
            record(
                "darwin-system-25.11",
                1,
                &["system-path", "home-manager-path"],
            ),
            record("system-path", 1, &["git-2.51.0"]),
            record("home-manager-path", 1, &["git-2.51.0", "jq-1.8.1"]),
            record("git-2.51.0", 10, &[]),
            record("jq-1.8.1", 5, &[]),
        ];
        assert_eq!(
            costs(records, &[]),
            [cost("git-2.51.0", 10, 0), cost("jq-1.8.1", 5, 0)]
        );
    }

    #[test]
    fn outputs_of_one_derivation_are_one_package() {
        let mut bin = record("jq-1.8.1-bin", 10, &["shared"]);
        let mut man = record("jq-1.8.1-man", 5, &["shared"]);
        bin.deriver = Some("jq.drv".into());
        man.deriver = Some("jq.drv".into());
        let records = vec![
            record("root", 1, &["jq-1.8.1-bin", "jq-1.8.1-man"]),
            bin,
            man,
            record("shared", 100, &[]),
        ];
        assert_eq!(costs(records, &[]), [cost("jq-1.8.1", 115, 0)]);
    }

    #[test]
    fn expand_opens_a_custom_environment() {
        let records = || {
            vec![
                record("root", 1, &["my-tools"]),
                record("my-tools", 1, &["a", "b"]),
                record("a", 10, &[]),
                record("b", 20, &[]),
            ]
        };
        assert_eq!(costs(records(), &[]), [cost("my-tools", 31, 0)]);
        assert_eq!(
            costs(records(), &["my-tools"]),
            [cost("b", 20, 0), cost("a", 10, 0)]
        );
    }

    #[test]
    fn several_roots_are_packages_themselves() {
        let records = vec![
            record("a", 10, &["base"]),
            record("b", 20, &["base"]),
            record("base", 100, &[]),
        ];
        assert_eq!(
            costs(records, &[]),
            [cost("b", 20, 100), cost("a", 10, 100)]
        );
    }

    #[test]
    fn why_reports_unreachable_targets() {
        let graph = ClosureGraph::new(vec![
            record("root", 1, &["a", "b"]),
            record("a", 1, &[]),
            record("b", 1, &[]),
        ])
        .unwrap();
        assert_eq!(
            why(&graph, None, "a", 1).unwrap()[0].chains[0],
            [path("root"), path("a")]
        );
        assert!(matches!(
            why(&graph, Some("a"), "b", 1),
            Err(Error::Unreachable { .. })
        ));
    }
}
