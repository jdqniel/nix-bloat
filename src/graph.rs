//! The closure as a validated directed graph, and the algorithms on it.

use std::collections::{HashMap, VecDeque};

use crate::{Error, Result, name, nix::PathRecord};

/// Index of a node in a [`ClosureGraph`].
pub type NodeId = usize;

#[derive(Debug, Clone)]
pub struct Node {
    pub path: String,
    pub nar_size: u64,
    pub deriver: Option<String>,
    /// Direct references, without self-references.
    pub references: Vec<NodeId>,
}

impl Node {
    pub fn name(&self) -> &str {
        name::store_name(&self.path)
    }
}

/// A complete closure: every reference resolves to a node, every node is
/// reachable from a root, and node order depends only on the store paths.
#[derive(Debug, Clone)]
pub struct ClosureGraph {
    nodes: Vec<Node>,
    roots: Vec<NodeId>,
}

impl ClosureGraph {
    pub fn new(mut records: Vec<PathRecord>) -> Result<Self> {
        if records.is_empty() {
            return Err(Error::EmptyClosure);
        }
        records.sort_by(|a, b| a.path.cmp(&b.path));
        if let Some(pair) = records.windows(2).find(|w| w[0].path == w[1].path) {
            return Err(Error::DuplicatePath(pair[0].path.clone()));
        }

        let ids: HashMap<&str, NodeId> = records
            .iter()
            .enumerate()
            .map(|(id, r)| (r.path.as_str(), id))
            .collect();
        let mut nodes = Vec::with_capacity(records.len());
        let mut is_referenced = vec![false; records.len()];
        for (id, record) in records.iter().enumerate() {
            let mut references = Vec::with_capacity(record.references.len());
            for reference in &record.references {
                let Some(&to) = ids.get(reference.as_str()) else {
                    return Err(Error::MissingReference {
                        from: record.path.clone(),
                        to: reference.clone(),
                    });
                };
                if to != id {
                    references.push(to);
                    is_referenced[to] = true;
                }
            }
            references.sort_unstable();
            references.dedup();
            nodes.push(Node {
                path: record.path.clone(),
                nar_size: record.nar_size,
                deriver: record.deriver.clone(),
                references,
            });
        }

        let roots = (0..nodes.len()).filter(|&id| !is_referenced[id]).collect();
        let graph = Self { nodes, roots };
        graph.validate(&records)?;
        Ok(graph)
    }

    fn validate(&self, records: &[PathRecord]) -> Result<()> {
        let reachable = self.reachable(&self.roots);
        if let Some(id) = reachable.iter().position(|reached| !reached) {
            return Err(Error::Cycle(self.nodes[id].path.clone()));
        }
        for &root in &self.roots {
            let actual = self.closure_size(&[root]);
            if let Some(expected) = records[root].closure_size
                && expected != actual
            {
                return Err(Error::SizeMismatch {
                    path: records[root].path.clone(),
                    expected,
                    actual,
                });
            }
        }
        Ok(())
    }

    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }

    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id]
    }

    /// Nodes that nothing else references.
    pub fn roots(&self) -> &[NodeId] {
        &self.roots
    }

    /// Size of the whole closure.
    pub fn total_size(&self) -> u64 {
        self.nodes.iter().map(|n| n.nar_size).sum()
    }

    /// Marks every node reachable from `starts`, which are included.
    pub fn reachable(&self, starts: &[NodeId]) -> Vec<bool> {
        let mut seen = vec![false; self.nodes.len()];
        let mut stack = starts.to_vec();
        while let Some(id) = stack.pop() {
            if !std::mem::replace(&mut seen[id], true) {
                stack.extend(&self.nodes[id].references);
            }
        }
        seen
    }

    /// Bytes reachable from `starts`, counting each store path once.
    pub fn closure_size(&self, starts: &[NodeId]) -> u64 {
        self.reachable(starts)
            .iter()
            .zip(&self.nodes)
            .filter_map(|(&reached, node)| reached.then_some(node.nar_size))
            .sum()
    }

    /// Finds the nodes a user means by `query`: a full path, a base name, a
    /// hash, a name with version, or a package name. The most specific kind
    /// that matches wins, so `python3-3.13.9` never matches other versions.
    pub fn find(&self, query: &str) -> Result<Vec<NodeId>> {
        let kinds: [fn(&Node, &str) -> bool; 4] = [
            |node, q| node.path == q || name::base_name(&node.path) == q,
            |node, q| {
                name::base_name(&node.path)
                    .strip_suffix(node.name())
                    .and_then(|hash| hash.strip_suffix('-'))
                    == Some(q)
            },
            |node, q| node.name() == q || name::without_output(node.name()) == q,
            |node, q| name::split(node.name()).0 == q,
        ];
        for matches in kinds {
            let found: Vec<_> = (0..self.nodes.len())
                .filter(|&id| matches(&self.nodes[id], query))
                .collect();
            if !found.is_empty() {
                return Ok(found);
            }
        }
        Err(Error::NoMatch {
            query: query.to_owned(),
            hint: self.suggest(query),
        })
    }

    fn suggest(&self, query: &str) -> String {
        let query = query.to_lowercase();
        let mut names: Vec<_> = self
            .nodes
            .iter()
            .map(Node::name)
            .filter(|name| name.to_lowercase().contains(&query))
            .collect();
        names.sort_unstable();
        names.dedup();
        names.truncate(5);
        if names.is_empty() {
            String::new()
        } else {
            format!("; did you mean {}?", names.join(", "))
        }
    }

    /// Finds up to `limit` of the shortest reference chains from `root` to
    /// `target`, both included, plus how many shortest chains exist.
    /// Returns `None` if `target` is not in the closure of `root`.
    pub fn shortest_chains(&self, root: NodeId, target: NodeId, limit: usize) -> Option<Chains> {
        let mut distance = vec![usize::MAX; self.nodes.len()];
        let mut count = vec![0u64; self.nodes.len()];
        let mut parents: Vec<Vec<NodeId>> = vec![Vec::new(); self.nodes.len()];
        let mut queue = VecDeque::from([root]);
        distance[root] = 0;
        count[root] = 1;
        while let Some(from) = queue.pop_front() {
            for &to in &self.nodes[from].references {
                if distance[to] == usize::MAX {
                    distance[to] = distance[from] + 1;
                    queue.push_back(to);
                }
                if distance[to] == distance[from] + 1 {
                    count[to] = count[to].saturating_add(count[from]);
                    parents[to].push(from);
                }
            }
        }
        if distance[target] == usize::MAX {
            return None;
        }

        // Every parent is one step closer to the root, so each partial chain
        // on the stack is guaranteed to complete.
        let mut chains = Vec::new();
        let mut stack = vec![vec![target]];
        while chains.len() < limit
            && let Some(mut chain) = stack.pop()
        {
            let head = chain[chain.len() - 1];
            if head == root {
                chain.reverse();
                chains.push(chain);
                continue;
            }
            for &parent in parents[head].iter().rev() {
                let mut longer = chain.clone();
                longer.push(parent);
                stack.push(longer);
            }
        }
        Some(Chains {
            total: count[target],
            chains,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chains {
    /// Number of distinct shortest chains, saturating.
    pub total: u64,
    /// Chains from root to target, at most as many as requested.
    pub chains: Vec<Vec<NodeId>>,
}

/// For each node, the sum of `weights` over the nodes it dominates, itself
/// included: exactly what becomes unreachable from `entry` if that node goes
/// away. Nodes that `entry` does not reach get 0.
///
/// Dominators use the iterative algorithm of Cooper, Harvey and Kennedy, "A
/// Simple, Fast Dominance Algorithm". Closures are acyclic, so it converges in
/// one pass.
pub fn dominated_weight(successors: &[Vec<usize>], entry: usize, weights: &[u64]) -> Vec<u64> {
    let order = reverse_postorder(successors, entry);
    let mut position = vec![usize::MAX; successors.len()];
    for (i, &node) in order.iter().enumerate() {
        position[node] = i;
    }
    let mut predecessors = vec![Vec::new(); order.len()];
    for (i, &node) in order.iter().enumerate() {
        for &to in &successors[node] {
            predecessors[position[to]].push(i);
        }
    }

    // From here on nodes are identified by position, so a dominator always
    // has a smaller number than what it dominates.
    let mut idom: Vec<Option<usize>> = vec![None; order.len()];
    idom[0] = Some(0);
    let mut changed = true;
    while changed {
        changed = false;
        for node in 1..order.len() {
            let dominator = predecessors[node]
                .iter()
                .copied()
                .filter(|&p| idom[p].is_some())
                .reduce(|a, b| common_dominator(&idom, a, b));
            if idom[node] != dominator {
                idom[node] = dominator;
                changed = true;
            }
        }
    }

    let mut subtree: Vec<u64> = order.iter().map(|&node| weights[node]).collect();
    for node in (1..order.len()).rev() {
        if let Some(dominator) = idom[node] {
            subtree[dominator] += subtree[node];
        }
    }
    position
        .iter()
        .map(|&i| subtree.get(i).copied().unwrap_or(0))
        .collect()
}

fn common_dominator(idom: &[Option<usize>], mut a: usize, mut b: usize) -> usize {
    while a != b {
        let deeper = if a > b { &mut a } else { &mut b };
        *deeper = idom[*deeper].expect("processed nodes have a dominator");
    }
    a
}

fn reverse_postorder(successors: &[Vec<usize>], entry: usize) -> Vec<usize> {
    let mut seen = vec![false; successors.len()];
    let mut order = Vec::new();
    let mut stack = vec![(entry, 0)];
    seen[entry] = true;
    while let Some((node, next)) = stack.last_mut() {
        if let Some(&to) = successors[*node].get(*next) {
            *next += 1;
            if !std::mem::replace(&mut seen[to], true) {
                stack.push((to, 0));
            }
        } else {
            order.push(*node);
            stack.pop();
        }
    }
    order.reverse();
    order
}

#[cfg(test)]
mod tests {
    use super::*;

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

    fn diamond() -> ClosureGraph {
        ClosureGraph::new(vec![
            record("root", 1, &["left", "right"]),
            record("left", 10, &["base"]),
            record("right", 100, &["base"]),
            record("base", 1000, &["base"]),
        ])
        .unwrap()
    }

    #[test]
    fn counts_shared_paths_once() {
        let graph = diamond();
        assert_eq!(graph.total_size(), 1111);
        assert_eq!(graph.closure_size(graph.roots()), 1111);
        assert_eq!(graph.closure_size(&graph.find("left").unwrap()), 1010);
    }

    #[test]
    fn ignores_self_references() {
        let graph = diamond();
        let base = graph.find("base").unwrap()[0];
        assert!(graph.node(base).references.is_empty());
        assert_eq!(graph.roots(), graph.find("root").unwrap());
    }

    #[test]
    fn rejects_broken_closures() {
        let build = |records| ClosureGraph::new(records).unwrap_err();
        assert!(matches!(build(vec![]), Error::EmptyClosure));
        assert!(matches!(
            build(vec![record("a", 1, &["gone"])]),
            Error::MissingReference { .. }
        ));
        assert!(matches!(
            build(vec![record("a", 1, &[]), record("a", 1, &[])]),
            Error::DuplicatePath(_)
        ));
        assert!(matches!(
            build(vec![
                record("root", 1, &[]),
                record("x", 1, &["y"]),
                record("y", 1, &["x"]),
            ]),
            Error::Cycle(_)
        ));
        let mut wrong = record("a", 1, &[]);
        wrong.closure_size = Some(2);
        assert!(matches!(build(vec![wrong]), Error::SizeMismatch { .. }));
    }

    #[test]
    fn finds_every_shortest_chain() {
        let graph = diamond();
        let id = |name| graph.find(name).unwrap()[0];
        let (root, base) = (id("root"), id("base"));
        let all = graph.shortest_chains(root, base, 10).unwrap();
        assert_eq!(all.total, 2);
        assert_eq!(
            all.chains,
            [vec![root, id("left"), base], vec![root, id("right"), base]]
        );
        let limited = graph.shortest_chains(root, base, 1).unwrap();
        assert_eq!((limited.total, limited.chains.len()), (2, 1));
        assert_eq!(graph.shortest_chains(base, root, 1), None);
        assert_eq!(
            graph.shortest_chains(root, root, 1).unwrap().chains,
            [vec![root]]
        );
    }

    #[test]
    fn prefers_the_most_specific_match() {
        let graph = ClosureGraph::new(vec![
            record(
                "root",
                1,
                &["python3-3.12.1", "python3-3.13.9", "jq-1.8.1-bin"],
            ),
            record("python3-3.12.1", 1, &[]),
            record("python3-3.13.9", 1, &[]),
            record("jq-1.8.1-bin", 1, &[]),
        ])
        .unwrap();
        assert_eq!(graph.find("python3").unwrap().len(), 2);
        assert_eq!(graph.find("python3-3.13.9").unwrap().len(), 1);
        assert_eq!(graph.find("jq-1.8.1").unwrap(), graph.find("jq").unwrap());
        assert_eq!(graph.find(&path("root")).unwrap(), graph.roots());
        let error = graph.find("ython").unwrap_err().to_string();
        assert!(error.contains("did you mean python3-3.12.1"), "{error}");
    }

    #[test]
    fn dominated_weight_of_a_diamond() {
        // 0 -> {1, 2} -> 3 -> 4, and 5 is unreachable.
        let successors = [vec![1, 2], vec![3], vec![3], vec![4], vec![], vec![4]];
        let weights = [1, 10, 100, 1000, 10000, 100000];
        assert_eq!(
            dominated_weight(&successors, 0, &weights),
            [11111, 10, 100, 11000, 10000, 0]
        );
    }
}
