//! Checks the graph metrics against brute force: remove each package by hand,
//! walk what is left, and compare with the dominator-based answer.

use std::{collections::HashSet, path::PathBuf};

use nix_bloat::{
    graph::ClosureGraph,
    nix::{self, PathRecord, Source},
    packages::{SortKey, analyze},
};

const GLUE: [&str; 8] = [
    "activation-user",
    "darwin-system-25.11.a1b2c3d",
    "etc",
    "home-manager-generation",
    "home-manager-path",
    "launchd",
    "nix-daemon.plist",
    "system-path",
];

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

/// Bytes still reachable from the root when glue no longer references
/// `removed`.
fn size_without(
    graph: &ClosureGraph,
    removed: &HashSet<&str>,
    is_glue: impl Fn(&str) -> bool,
) -> u64 {
    let mut seen = HashSet::new();
    let mut stack = graph.roots().to_vec();
    let mut size = 0;
    while let Some(id) = stack.pop() {
        if !seen.insert(id) {
            continue;
        }
        let node = graph.node(id);
        size += node.nar_size;
        let cut = is_glue(node.name());
        stack.extend(
            node.references
                .iter()
                .filter(|&&to| !(cut && removed.contains(graph.node(to).path.as_str()))),
        );
    }
    size
}

fn assert_matches_brute_force(graph: &ClosureGraph, is_glue: impl Fn(&str) -> bool) -> usize {
    let analysis = analyze(graph, SortKey::Unique, &[]).unwrap();
    for package in &analysis.packages {
        let removed = package.paths.iter().map(String::as_str).collect();
        let freed = graph.total_size() - size_without(graph, &removed, &is_glue);
        assert_eq!(package.unique_bytes, freed, "{}", package.name);
        assert_eq!(
            package.unique_bytes + package.shared_bytes,
            package.closure_bytes
        );
    }
    analysis.packages.len()
}

#[test]
fn unique_size_matches_brute_force_on_a_system() {
    let graph = Source::File(fixture("generation-41.json")).load().unwrap();
    let packages = assert_matches_brute_force(&graph, |name| GLUE.contains(&name));
    assert_eq!(packages, 12);
}

#[test]
fn unique_size_matches_brute_force_on_random_graphs() {
    for seed in 1..=300 {
        let graph = ClosureGraph::new(random_closure(seed)).unwrap();
        assert_matches_brute_force(&graph, |name| name == "root");
    }
}

/// Every size in the fixtures was computed independently of this crate.
#[test]
fn closure_size_matches_nix_for_every_path() {
    for name in ["diamond.json", "generation-41.json", "generation-42.json"] {
        let records = nix::parse(&std::fs::read(fixture(name)).unwrap()).unwrap();
        let graph = ClosureGraph::new(records.clone()).unwrap();
        for record in records {
            let id = graph.find(&record.path).unwrap();
            assert_eq!(
                Some(graph.closure_size(&id)),
                record.closure_size,
                "{}",
                record.path
            );
        }
    }
}

/// A random acyclic closure with a single root. Sizes are powers of two, so
/// two different sets of paths can never add up to the same number.
fn random_closure(seed: u64) -> Vec<PathRecord> {
    let mut state = seed;
    let mut random = |bound: usize| {
        // Knuth's MMIX linear congruential generator.
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (state >> 33) as usize % bound
    };
    let count = 3 + random(30);
    let path = |i: usize| match i {
        0 => format!("/nix/store/{:032}-root", 0),
        _ => format!("/nix/store/{i:032}-package"),
    };
    let mut references = vec![Vec::new(); count];
    for to in 1..count {
        for _ in 0..=random(3) {
            references[random(to)].push(path(to));
        }
    }
    references
        .into_iter()
        .enumerate()
        .map(|(i, references)| PathRecord {
            path: path(i),
            nar_size: 1 << i,
            references,
            deriver: None,
            closure_size: None,
        })
        .collect()
}
