//! What is moved at a point of a proc, for the `inspect` tool.
//!
//! This only reads the graph: it works out, like [`Graph::analyze`], what is moved at the start
//! of each block, but keeps for each variable whether it is moved on every path that reaches the
//! point or only on some. It reports nothing and changes nothing.

use std::collections::{HashMap, HashSet};

use super::{Block, BlockId, Event, EventKind, Graph};
use crate::ast::Position;

/// A point in the walk: the events of a block that came before it.
#[derive(Debug, Clone, Copy)]
pub(in crate::check) struct Point {
    block: BlockId,
    events: usize,
}

/// A variable that is moved at a point.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MovedLocal {
    pub(crate) local: Box<str>,
    /// Moved on every path that reaches the point, and not only on some.
    pub(crate) every: bool,
    /// Where it was moved: on the first path that moved it.
    pub(crate) at: Position,
}

/// What is moved at a point: on some path, on every path, and whether the point is reached.
#[derive(Debug, Clone, Default)]
struct Flow {
    may: HashMap<Box<str>, Position>,
    must: HashSet<Box<str>>,
    dead: bool,
}

impl Flow {
    /// The state where several paths meet, as [`super::State::join`] does it, with the
    /// variables that every path moved.
    fn join(flows: &[&Self]) -> Self {
        let live: Vec<&Self> = flows.iter().copied().filter(|flow| !flow.dead).collect();
        let dead = live.is_empty();
        let paths = if dead { flows } else { &live };
        let mut joined = Self {
            dead,
            ..Self::default()
        };
        for flow in paths {
            for (local, position) in &flow.may {
                joined.may.entry(local.clone()).or_insert(*position);
            }
        }
        if let Some((first, rest)) = paths.split_first() {
            joined.must = first
                .must
                .iter()
                .filter(|local| rest.iter().all(|flow| flow.must.contains(*local)))
                .cloned()
                .collect();
        }
        joined
    }

    fn apply(&mut self, event: &Event) {
        match event.kind {
            EventKind::Use(_) => {}
            EventKind::Move => {
                self.may.insert(event.local.clone(), event.position);
                self.must.insert(event.local.clone());
            }
            EventKind::Assign => {
                self.may.remove(&event.local);
                self.must.remove(&event.local);
            }
        }
    }

    fn moved(&self) -> Vec<MovedLocal> {
        let mut moved: Vec<MovedLocal> = self
            .may
            .iter()
            .map(|(local, at)| MovedLocal {
                local: local.clone(),
                every: self.must.contains(local),
                at: *at,
            })
            .collect();
        moved.sort_by(|left, right| left.local.cmp(&right.local));
        moved
    }
}

impl Graph {
    /// Where the walk is now.
    pub(in crate::check) fn point(&self) -> Point {
        Point {
            block: self.current,
            events: self.blocks[self.current.0].events.len(),
        }
    }

    /// What is moved at each of `points`, which this graph made.
    pub(in crate::check) fn moved_at(&self, points: &[Point]) -> Vec<Vec<MovedLocal>> {
        let mut starts: Vec<Flow> = Vec::with_capacity(self.blocks.len());
        let mut ends: Vec<Flow> = Vec::with_capacity(self.blocks.len());
        for (index, block) in self.blocks.iter().enumerate() {
            let mut start = if index == 0 {
                Flow::default()
            } else {
                let preds: Vec<&Flow> = block.preds.iter().map(|edge| &ends[edge.from.0]).collect();
                Flow::join(&preds)
            };
            start.dead |= index != 0 && (block.after_jump || block.preds.is_empty());
            let mut end = start.clone();
            for event in &block.events {
                end.apply(event);
            }
            starts.push(start);
            ends.push(end);
        }
        points
            .iter()
            .map(|point| {
                let block: &Block = &self.blocks[point.block.0];
                let mut flow = starts[point.block.0].clone();
                for event in block.events.iter().take(point.events) {
                    flow.apply(event);
                }
                flow.moved()
            })
            .collect()
    }

    /// Where each variable was last used or moved.
    pub(in crate::check) fn last_uses(&self) -> HashMap<Box<str>, Position> {
        let mut events: Vec<&Event> = self.blocks.iter().flat_map(|block| &block.events).collect();
        events.sort_unstable_by_key(|event| event.number);
        events
            .into_iter()
            .filter(|event| !matches!(event.kind, EventKind::Assign))
            .map(|event| (event.local.clone(), event.position))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(line: u32) -> Position {
        Position { line, col: 1 }
    }

    #[test]
    fn a_move_on_one_path_is_moved_on_some_path_after_the_join() {
        let mut graph = Graph::new();
        let start = graph.current();
        graph.branch(start);
        graph.move_of("v0_p", at(1));
        let then = graph.current();
        graph.branch(start);
        let otherwise = graph.current();
        graph.join(&[then, otherwise]);
        let moved = graph.moved_at(&[graph.point()]);
        assert_eq!(
            moved[0],
            [MovedLocal {
                local: "v0_p".into(),
                every: false,
                at: at(1)
            }]
        );
    }

    #[test]
    fn a_move_on_both_paths_is_moved_on_every_path() {
        let mut graph = Graph::new();
        let start = graph.current();
        graph.branch(start);
        graph.move_of("v0_p", at(1));
        let then = graph.current();
        graph.branch(start);
        graph.move_of("v0_p", at(2));
        let otherwise = graph.current();
        graph.join(&[then, otherwise]);
        let moved = graph.moved_at(&[graph.point()]);
        assert_eq!(moved[0].len(), 1);
        assert!(moved[0][0].every);
        assert_eq!(moved[0][0].at, at(1));
    }

    #[test]
    fn a_new_value_ends_the_move_and_a_jump_adds_nothing() {
        let mut graph = Graph::new();
        graph.move_of("v0_p", at(1));
        let moved = graph.point();
        graph.assign("v0_p", at(2));
        let start = graph.current();
        graph.branch(start);
        graph.move_of("v0_q", at(3));
        graph.jump();
        let then = graph.current();
        graph.branch(start);
        let otherwise = graph.current();
        graph.join(&[then, otherwise]);
        let after = graph.point();
        graph.use_of("v0_p", "p", at(4));
        let found = graph.moved_at(&[moved, after]);
        assert_eq!(found[0].len(), 1, "p is moved before the new value");
        assert!(found[1].is_empty(), "the move of q never reaches the join");
        assert_eq!(graph.last_uses().get("v0_p"), Some(&at(4)));
    }
}
