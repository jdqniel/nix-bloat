//! What changed between two closures, by package name.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use crate::{graph::ClosureGraph, name};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Added,
    Removed,
    Grew,
    Shrank,
    /// Different store paths, same total size.
    Rebuilt,
}

/// One side of a change: every store path that shares a package name.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Side {
    pub versions: BTreeSet<String>,
    pub path_count: usize,
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Change {
    pub name: String,
    pub status: Status,
    pub delta_bytes: i64,
    pub old: Side,
    pub new: Side,
}

#[derive(Debug, Clone, Serialize)]
pub struct Diff {
    pub old_bytes: u64,
    pub new_bytes: u64,
    pub delta_bytes: i64,
    pub old_path_count: usize,
    pub new_path_count: usize,
    pub change_count: usize,
    /// How many of the changes are rebuilds of the same size.
    pub rebuilt_count: usize,
    /// Largest absolute change first.
    pub changes: Vec<Change>,
}

/// Compares two closures. Store hashes change on every rebuild, so paths are
/// matched by package name and their sizes added up.
pub fn diff(old: &ClosureGraph, new: &ClosureGraph) -> Diff {
    let (old_sides, new_sides) = (by_name(old), by_name(new));
    let names: BTreeSet<_> = old_sides.keys().chain(new_sides.keys()).collect();

    let mut changes: Vec<_> = names
        .into_iter()
        .filter_map(|name| compare(name, old_sides.get(name), new_sides.get(name)))
        .collect();
    changes.sort_by_key(|c| std::cmp::Reverse(c.delta_bytes.unsigned_abs()));

    Diff {
        old_bytes: old.total_size(),
        new_bytes: new.total_size(),
        delta_bytes: delta(old.total_size(), new.total_size()),
        old_path_count: old.nodes().len(),
        new_path_count: new.nodes().len(),
        change_count: changes.len(),
        rebuilt_count: changes
            .iter()
            .filter(|c| c.status == Status::Rebuilt)
            .count(),
        changes,
    }
}

type Group<'a> = (Side, BTreeSet<&'a str>);

fn by_name(graph: &ClosureGraph) -> BTreeMap<&str, Group<'_>> {
    let mut groups: BTreeMap<&str, Group> = BTreeMap::new();
    for node in graph.nodes() {
        let (pname, version) = name::split(node.name());
        let (side, paths) = groups.entry(pname).or_default();
        if !version.is_empty() {
            side.versions.insert(version.to_owned());
        }
        side.path_count += 1;
        side.bytes += node.nar_size;
        paths.insert(&node.path);
    }
    groups
}

fn compare(name: &str, old: Option<&Group>, new: Option<&Group>) -> Option<Change> {
    let side = |group: Option<&Group>| group.map(|(side, _)| side.clone()).unwrap_or_default();
    let (old_side, new_side) = (side(old), side(new));
    let delta_bytes = delta(old_side.bytes, new_side.bytes);
    let status = match (old, new) {
        (None, _) => Status::Added,
        (_, None) => Status::Removed,
        (Some((_, old_paths)), Some((_, new_paths))) if old_paths == new_paths => return None,
        _ if delta_bytes > 0 => Status::Grew,
        _ if delta_bytes < 0 => Status::Shrank,
        _ => Status::Rebuilt,
    };
    Some(Change {
        name: name.to_owned(),
        status,
        delta_bytes,
        old: old_side,
        new: new_side,
    })
}

fn delta(old: u64, new: u64) -> i64 {
    new.cast_signed() - old.cast_signed()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nix::PathRecord;

    /// Builds a flat closure from (hash letter, name, size).
    fn closure(paths: &[(char, &str, u64)]) -> ClosureGraph {
        let records = paths
            .iter()
            .map(|(hash, name, nar_size)| PathRecord {
                path: format!("/nix/store/{}-{name}", hash.to_string().repeat(32)),
                nar_size: *nar_size,
                references: vec![],
                deriver: None,
                closure_size: None,
            })
            .collect();
        ClosureGraph::new(records).unwrap()
    }

    #[test]
    fn classifies_every_kind_of_change() {
        let old = closure(&[
            ('a', "same-1.0", 1),
            ('b', "gone-1.0", 50),
            ('c', "up-1.0", 10),
            ('d', "down-1.0", 10),
            ('e', "again-1.0", 7),
        ]);
        let new = closure(&[
            ('a', "same-1.0", 1),
            ('b', "fresh-1.0", 40),
            ('f', "up-2.0", 40),
            ('g', "down-1.1", 5),
            ('h', "again-1.0", 7),
        ]);
        let diff = diff(&old, &new);
        let got: Vec<_> = diff
            .changes
            .iter()
            .map(|c| (c.name.as_str(), c.status, c.delta_bytes))
            .collect();
        assert_eq!(
            got,
            [
                ("gone", Status::Removed, -50),
                ("fresh", Status::Added, 40),
                ("up", Status::Grew, 30),
                ("down", Status::Shrank, -5),
                ("again", Status::Rebuilt, 0),
            ]
        );
        assert_eq!(diff.delta_bytes, 15);
        assert_eq!(
            diff.changes.iter().map(|c| c.delta_bytes).sum::<i64>(),
            diff.delta_bytes
        );
    }

    #[test]
    fn a_second_copy_makes_a_package_grow() {
        let old = closure(&[('a', "openssl-3.6.0", 10)]);
        let new = closure(&[('a', "openssl-3.6.0", 10), ('b', "openssl-3.5.4", 9)]);
        let change = &diff(&old, &new).changes[0];
        assert_eq!((change.status, change.delta_bytes), (Status::Grew, 9));
        assert_eq!((change.old.path_count, change.new.path_count), (1, 2));
        assert_eq!(change.new.versions.len(), 2);
    }
}
