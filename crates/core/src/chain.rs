//! Joins pieces of path end to end through the nodes they share; a port of web/src/tiles/chain.ts,
//! which the shed strokes use.

use std::collections::HashMap;

/// One step of a chain: a piece, and whether it is walked tail to head.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step {
    /// The piece's index.
    pub path: usize,
    /// Whether it runs backwards in the chain.
    pub reversed: bool,
}

/// Pieces joined into one line, and whether the line comes back round on itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chain {
    /// The pieces in walk order.
    pub steps: Vec<Step>,
    /// Whether the last joins the first.
    pub closed: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Second {
    End(usize),
    // More than two ends meet at the node, so no single line runs through it.
    Fork,
}

/// Chains pieces given as each one's (head, tail) node, `None` for an end joined to nothing. The
/// pieces come in no walk order, so chains are walked out both ways; exactly two ends at a node
/// are a join.
pub fn chain_paths(ends: &[(Option<usize>, Option<usize>)]) -> Vec<Chain> {
    // An end is `path * 2`, plus one for the tail.
    let mut first: HashMap<usize, usize> = HashMap::new();
    let mut second: HashMap<usize, Second> = HashMap::new();
    for (path, &(head, tail)) in ends.iter().enumerate() {
        for (node, end) in [(head, path * 2), (tail, path * 2 + 1)] {
            let Some(node) = node else {
                continue;
            };
            if let std::collections::hash_map::Entry::Vacant(slot) = first.entry(node) {
                slot.insert(end);
            } else {
                let next = if second.contains_key(&node) {
                    Second::Fork
                } else {
                    Second::End(end)
                };
                second.insert(node, next);
            }
        }
    }

    // None unless exactly two ends meet at `node`; a path whose two ends are the node fills its own pair.
    let neighbor = |path: usize, node: usize| -> Option<usize> {
        let Some(&Second::End(other)) = second.get(&node) else {
            return None;
        };
        let one = first[&node];
        if one >> 1 == other >> 1 {
            None
        } else if one >> 1 == path {
            Some(other >> 1)
        } else {
            Some(one >> 1)
        }
    };

    let mut taken = vec![false; ends.len()];
    // Reaching a taken path can only mean the chain came back round on itself.
    let follow = |taken: &mut Vec<bool>, path: usize, node: Option<usize>| -> (Vec<Step>, bool) {
        let mut steps = Vec::new();
        let mut current = path;
        let mut exit = node;
        loop {
            let Some(next) = exit.and_then(|exit| neighbor(current, exit)) else {
                return (steps, false);
            };
            if taken[next] {
                return (steps, true);
            }
            taken[next] = true;
            let forward = ends[next].0 == exit;
            steps.push(Step {
                path: next,
                reversed: !forward,
            });
            exit = if forward { ends[next].1 } else { ends[next].0 };
            current = next;
        }
    };

    let mut chains = Vec::new();
    for path in 0..ends.len() {
        if taken[path] {
            continue;
        }
        taken[path] = true;
        let (before, closed_before) = follow(&mut taken, path, ends[path].0);
        let (after, closed_after) = follow(&mut taken, path, ends[path].1);
        let mut steps: Vec<Step> = before
            .into_iter()
            .rev()
            .map(|step| Step {
                path: step.path,
                reversed: !step.reversed,
            })
            .collect();
        steps.push(Step {
            path,
            reversed: false,
        });
        steps.extend(after);
        chains.push(Chain {
            steps,
            closed: closed_before || closed_after,
        });
    }
    chains
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pieces_join_through_shared_nodes_in_either_direction() {
        // 0: 1->2, 1: 3->2 (reversed), 2: 3->4; node 5 is a dead end.
        let chains = chain_paths(&[(Some(1), Some(2)), (Some(3), Some(2)), (Some(3), Some(4))]);
        assert_eq!(chains.len(), 1);
        assert_eq!(
            chains[0].steps,
            [
                Step {
                    path: 0,
                    reversed: false
                },
                Step {
                    path: 1,
                    reversed: true
                },
                Step {
                    path: 2,
                    reversed: false
                },
            ]
        );
        assert!(!chains[0].closed);
    }

    #[test]
    fn a_ring_closes_and_a_fork_stops() {
        let ring = chain_paths(&[(Some(1), Some(2)), (Some(2), Some(3)), (Some(3), Some(1))]);
        assert_eq!(ring.len(), 1);
        assert!(ring[0].closed);
        let fork = chain_paths(&[(Some(1), Some(2)), (Some(2), Some(3)), (Some(2), Some(4))]);
        assert_eq!(fork.len(), 3);
        let own = chain_paths(&[(Some(1), Some(1))]);
        assert_eq!(own.len(), 1);
        assert!(!own[0].closed);
    }
}
