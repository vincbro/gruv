//! What is moved at a point of a proc, for the `inspect` tool.
//!
//! This only reads the graph: it works out, like [`Graph::analyze`], what is moved and what is
//! still owned at the start of each block, but keeps for each variable whether that holds on
//! every path that reaches the point or only on some. It reports nothing and changes nothing.

use std::collections::{HashMap, HashSet};

use super::{Block, BlockId, Disposal, Event, EventKind, Graph, later};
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
    /// How: moved, freed or leaked.
    pub(crate) how: Disposal,
}

/// An owner that is still owned at a point: it is still due to be freed, moved or leaked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OwedLocal {
    pub(crate) local: Box<str>,
    /// Owned on every path that reaches the point, and not only on some.
    pub(crate) every: bool,
    /// Where it was last used, or declared.
    pub(crate) last: Position,
}

/// What the graph says at one point.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct PointFlow {
    pub(crate) moved: Vec<MovedLocal>,
    pub(crate) owed: Vec<OwedLocal>,
}

/// What is moved and owned at a point: on some path, on every path, and whether the point is
/// reached.
#[derive(Debug, Clone, Default)]
struct Flow {
    may: HashMap<Box<str>, (Position, Disposal)>,
    must: HashSet<Box<str>>,
    owned_may: HashMap<Box<str>, Position>,
    owned_must: HashSet<Box<str>>,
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
            for (local, moved) in &flow.may {
                joined.may.entry(local.clone()).or_insert(*moved);
            }
            for (local, last) in &flow.owned_may {
                let entry = joined.owned_may.entry(local.clone()).or_insert(*last);
                *entry = later(*entry, *last);
            }
        }
        if let Some((first, rest)) = paths.split_first() {
            joined.must = first
                .must
                .iter()
                .filter(|local| rest.iter().all(|flow| flow.must.contains(*local)))
                .cloned()
                .collect();
            joined.owned_must = first
                .owned_must
                .iter()
                .filter(|local| rest.iter().all(|flow| flow.owned_must.contains(*local)))
                .cloned()
                .collect();
        }
        joined
    }

    fn apply(&mut self, event: &Event) {
        match event.kind {
            EventKind::Use(_) => {
                if let Some(last) = self.owned_may.get_mut(&event.local) {
                    *last = later(*last, event.position);
                }
            }
            EventKind::Move(disposal) => {
                self.may
                    .insert(event.local.clone(), (event.position, disposal));
                self.must.insert(event.local.clone());
                self.owned_may.remove(&event.local);
                self.owned_must.remove(&event.local);
            }
            EventKind::Assign { owner } => {
                self.may.remove(&event.local);
                self.must.remove(&event.local);
                if owner {
                    self.own(event);
                }
            }
            EventKind::Own => {
                self.may.remove(&event.local);
                self.must.remove(&event.local);
                self.own(event);
            }
            EventKind::Exit(_) => {}
        }
    }

    fn own(&mut self, event: &Event) {
        self.owned_may.insert(event.local.clone(), event.position);
        self.owned_must.insert(event.local.clone());
    }

    fn flow(&self) -> PointFlow {
        let mut moved: Vec<MovedLocal> = self
            .may
            .iter()
            .map(|(local, (at, how))| MovedLocal {
                local: local.clone(),
                every: self.must.contains(local),
                at: *at,
                how: *how,
            })
            .collect();
        moved.sort_by(|left, right| left.local.cmp(&right.local));
        let mut owed: Vec<OwedLocal> = self
            .owned_may
            .iter()
            .map(|(local, last)| OwedLocal {
                local: local.clone(),
                every: self.owned_must.contains(local),
                last: *last,
            })
            .collect();
        owed.sort_by(|left, right| left.local.cmp(&right.local));
        PointFlow { moved, owed }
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

    /// What is moved and owned at each of `points`, which this graph made.
    pub(in crate::check) fn flow_at(&self, points: &[Point]) -> Vec<PointFlow> {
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
                flow.flow()
            })
            .collect()
    }

    /// Where each variable was last used or moved.
    pub(in crate::check) fn last_uses(&self) -> HashMap<Box<str>, Position> {
        let mut events: Vec<&Event> = self.blocks.iter().flat_map(|block| &block.events).collect();
        events.sort_unstable_by_key(|event| event.number);
        events
            .into_iter()
            .filter(|event| !matches!(event.kind, EventKind::Assign { .. } | EventKind::Exit(_)))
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
        let moved = graph.flow_at(&[graph.point()]);
        assert_eq!(
            moved[0].moved,
            [MovedLocal {
                local: "v0_p".into(),
                every: false,
                at: at(1),
                how: Disposal::Moved,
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
        let moved = graph.flow_at(&[graph.point()]);
        assert_eq!(moved[0].moved.len(), 1);
        assert!(moved[0].moved[0].every);
        assert_eq!(moved[0].moved[0].at, at(1));
    }

    #[test]
    fn a_new_value_ends_the_move_and_a_jump_adds_nothing() {
        let mut graph = Graph::new();
        graph.move_of("v0_p", at(1));
        let moved = graph.point();
        graph.assign("v0_p", at(2), false);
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
        let found = graph.flow_at(&[moved, after]);
        assert_eq!(found[0].moved.len(), 1, "p is moved before the new value");
        assert!(
            found[1].moved.is_empty(),
            "the move of q never reaches the join"
        );
        assert_eq!(graph.last_uses().get("v0_p"), Some(&at(4)));
    }
}
