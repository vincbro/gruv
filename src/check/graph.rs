//! The control flow of one proc, as far as moves care about it.
//!
//! The checker adds to a [`Graph`] as it walks the body: what happens to each variable
//! (used, moved, given a new value) and where the paths split and meet (`if`, `&&` and `||`,
//! loops, `break`, `continue` and `return`). Nothing is decided during the walk. When it is
//! done, [`Graph::analyze`] works out which variables are moved on which paths, and what
//! use of a moved variable there is.
//!
//! # Representation
//!
//! - A **block** is a run of events with no branch inside. Its **predecessors** are the
//!   blocks that can run right before it, in the order they were added. Blocks are numbered
//!   in the order they are made, and a block only follows lower numbers, so going through
//!   them in order visits every block after all of its predecessors. A loop's way back to its
//!   start is not a predecessor but a **back edge**, so no block follows a higher one.
//! - What is moved at a point is a set of variables, each with the place of the move. At a
//!   **join** (a block with several predecessors) the sets are united: a variable moved on
//!   some path is moved afterwards, and keeps the place from the first predecessor that
//!   moved it. A move is "on every path", "on some path" or "on no path" by whether a
//!   variable is in every set, in some or in none. The checker treats the last two the same:
//!   the variable cannot be used.
//! - After a `return`, `break` or `continue` the walk goes on in a fresh block that is
//!   **dead**: the code is still checked, with what was moved at the jump, but a dead block
//!   adds nothing to the join it feeds. That is how `if c { f(@p); return; } use(p)` is fine.
//! - A loop is analyzed as its first pass, the way the checker walks it: the back edge is not
//!   a predecessor of the loop's head. Then what is moved when the next pass would start
//!   (at the back edge) is compared with what was moved when the loop was entered. A variable
//!   that is declared outside the loop and moved only in the loop is moved in a loop. This is
//!   enough because a variable is declared once, and a declaration inside the loop is not moved
//!   when the pass starts.
//!
//! # Owners
//!
//! A variable that owns memory (see [`Declarations::owes`](super::Declarations::owes)) is
//! **declared as an owner** when it comes into being, and it owes a `free`, a move or a `leak`
//! until one of them happens. The state also keeps the owners that are **still owned** at a
//! point, each with the place it was last used, and joins them by union: an owner that is freed
//! on one path and not on the other is still owned afterwards. Where a scope ends, and at each
//! `return`, `break` and `continue`, the checker adds an **exit** event for every owner that
//! goes out of reach, and an owner that is still owned at an exit is an error, unless the exit
//! cannot be reached. Giving an owner a new value while it is still owned is an error too.
//!
//! A `while` with a step is a head (the condition), a body, a **latch** (where the body's end
//! and every `continue` meet, followed by the step) and an exit (where the condition's
//! end and every `break` meet).
//!
//! # Order of errors
//!
//! The checker used to stop at the first error it met while walking. To keep that error
//! first, each event has a number (how many events came before it), the analysis finds the
//! error whose event is the earliest, and a proc gives that one if it comes before where the
//! walk failed (see [`Graph::events`]).

use std::collections::HashMap;

pub(super) use states::Point;
pub(crate) use states::{MovedLocal, OwedLocal};

use super::{Error, variable};
use crate::ast::Position;

/// Past this many events the invariants are no longer checked after every call.
const MAX_CHECKED_EVENTS: usize = 2000;

/// The index of a block, in the order the blocks were made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct BlockId(usize);

/// How a variable's value was given up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Disposal {
    /// `@x`: the value went somewhere else.
    Moved,
    /// `@x.free()`.
    Freed,
    /// `@x.leak()`.
    Leaked,
}

impl Disposal {
    fn verb(self) -> &'static str {
        match self {
            Self::Moved => "moved",
            Self::Freed => "freed",
            Self::Leaked => "leaked",
        }
    }
}

#[derive(Debug)]
enum EventKind {
    /// The variable is read, borrowed or written to, and has to be there. The name is as
    /// it was written.
    Use(Box<str>),
    Move(Disposal),
    /// The whole variable gets a new value, and `owner` says that it owns memory.
    Assign {
        owner: bool,
    },
    /// The variable comes into being and owns memory.
    Own,
    /// The variable goes out of reach here, and the text says how.
    Exit(&'static str),
}

#[derive(Debug)]
struct Event {
    local: Box<str>,
    position: Position,
    kind: EventKind,
    /// How many events were made before this one.
    number: usize,
}

#[derive(Debug, Clone, Copy)]
struct Edge {
    from: BlockId,
}

#[derive(Debug, Default)]
struct Block {
    events: Vec<Event>,
    /// The blocks that run right before this one, in the order they were added.
    preds: Vec<Edge>,
    /// Nothing here runs: it follows a `return`, `break` or `continue`.
    after_jump: bool,
    /// Nothing reaches the end of the block, because of a jump before it or because every
    /// block before it is dead. The analysis finds the same blocks dead.
    dead: bool,
}

/// A loop that is still being walked.
#[derive(Debug)]
struct OpenLoop {
    position: Position,
    /// The block that runs right before the loop.
    entry: BlockId,
    /// How many locals were declared when the loop started: a local with a number below it
    /// is declared outside the loop.
    locals: usize,
    /// The last block of the condition, which can leave the loop.
    condition_end: Option<BlockId>,
    /// The blocks that end in a `break`, and in a `continue`.
    breaks: Vec<BlockId>,
    continues: Vec<BlockId>,
}

/// A loop that was walked to its end.
#[derive(Debug)]
struct ClosedLoop {
    position: Position,
    entry: BlockId,
    locals: usize,
    /// The last block of the step: what is moved there is moved when the next pass starts.
    back: BlockId,
    /// How many events there were when the loop ended.
    number: usize,
}

/// The control flow of one proc.
///
/// Invariants, after every call:
/// - there is at least one block, and `current` is one of them;
/// - a block's predecessors have lower numbers than the block, so the numbers are a
///   topological order of the graph without its back edges;
/// - the event numbers are the numbers `0..events` in the order they were made, and the
///   log of moves holds the local of each `Move` event, in that order;
/// - the blocks that an open loop collected, and the entry and back edge of a loop, exist,
///   and a closed loop's entry is before its back edge.
pub(super) struct Graph {
    blocks: Vec<Block>,
    current: BlockId,
    events: usize,
    moves: Vec<Box<str>>,
    open: Vec<OpenLoop>,
    closed: Vec<ClosedLoop>,
}

/// What is moved and what is owned at one point of the analysis, and whether the point can be
/// reached.
#[derive(Debug, Clone, Default)]
struct State {
    moved: HashMap<Box<str>, (Position, Disposal)>,
    /// The owners that are still owned, and where each was last used.
    owned: HashMap<Box<str>, Position>,
    dead: bool,
}

/// The error for using a variable after it was given up.
fn use_after(use_at: Position, name: &str, at: Position, disposal: Disposal) -> Error {
    match disposal {
        Disposal::Moved => Error::UseAfterMove(use_at, name.into(), at),
        Disposal::Freed | Disposal::Leaked => {
            Error::UseAfterFree(use_at, name.into(), at, disposal.verb())
        }
    }
}

/// The later of two places in a file.
fn later(left: Position, right: Position) -> Position {
    if (right.line, right.col) > (left.line, left.col) {
        right
    } else {
        left
    }
}

impl State {
    /// The state where several paths meet. Paths that cannot be reached are left out unless
    /// there are no others.
    fn join(states: impl IntoIterator<Item = Self>) -> Self {
        let (mut live, mut dead): (Option<Self>, Self) = (None, Self::default());
        for state in states {
            let target = if state.dead {
                &mut dead
            } else {
                live.get_or_insert_with(Self::default)
            };
            for (local, moved) in state.moved {
                target.moved.entry(local).or_insert(moved);
            }
            for (local, last) in state.owned {
                let entry = target.owned.entry(local).or_insert(last);
                *entry = later(*entry, last);
            }
        }
        live.unwrap_or(Self { dead: true, ..dead })
    }
}

impl State {
    /// What the event does to the state, and the error it is, if it is one.
    fn apply(&mut self, event: &Event, report: &mut impl FnMut(usize, Error)) {
        match &event.kind {
            EventKind::Use(name) => {
                if let Some((at, disposal)) = self.moved.get(&event.local) {
                    report(
                        event.number,
                        use_after(event.position, name, *at, *disposal),
                    );
                } else if let Some(last) = self.owned.get_mut(&event.local) {
                    *last = later(*last, event.position);
                }
            }
            EventKind::Move(disposal) => {
                self.moved
                    .insert(event.local.clone(), (event.position, *disposal));
                self.owned.remove(&event.local);
            }
            EventKind::Assign { owner } => {
                if *owner && self.owned.contains_key(&event.local) {
                    let name = variable::written_name(&event.local);
                    report(event.number, Error::OverwritesOwner(event.position, name));
                }
                self.moved.remove(&event.local);
                if *owner {
                    self.owned.insert(event.local.clone(), event.position);
                }
            }
            EventKind::Own => {
                self.moved.remove(&event.local);
                self.owned.insert(event.local.clone(), event.position);
            }
            EventKind::Exit(leaves) => {
                if let (false, Some(last)) = (self.dead, self.owned.get(&event.local)) {
                    report(
                        event.number,
                        Error::NotFreed {
                            position: event.position,
                            name: variable::written_name(&event.local),
                            last: *last,
                            leaves,
                        },
                    );
                }
            }
        }
    }
}

impl ClosedLoop {
    /// The error if a variable from outside the loop that was not moved when the loop was
    /// entered is moved when the next pass would start. `after` is the state at the end of
    /// each block.
    fn again(&self, after: &[State], blocks: &[Block]) -> Option<(usize, Error)> {
        let next = &after[self.back.0];
        if next.dead {
            return None;
        }
        let before = &after[self.entry.0];
        if let Some(error) = self.renewed(next, before, blocks) {
            return Some(error);
        }
        let (local, (position, _)) = next
            .moved
            .iter()
            .filter(|(local, _)| {
                let outside = variable::number(local).is_some_and(|number| number < self.locals);
                outside && !before.moved.contains_key(*local)
            })
            .min_by_key(|(local, _)| variable::number(local))?;
        let name = variable::written_name(local);
        Some((
            self.number,
            Error::MovedInLoop(self.position, name, *position),
        ))
    }
}

impl ClosedLoop {
    /// The error if a variable from outside the loop that was not owned when the loop was
    /// entered is owned when the next pass would start: the loop gave it a new value, and
    /// the next pass gives it another one over the first.
    fn renewed(&self, next: &State, before: &State, blocks: &[Block]) -> Option<(usize, Error)> {
        let local = next
            .owned
            .keys()
            .filter(|local| {
                let outside = variable::number(local).is_some_and(|number| number < self.locals);
                outside && !before.owned.contains_key(*local)
            })
            .min_by_key(|local| variable::number(local))?;
        let event = blocks[self.entry.0 + 1..=self.back.0]
            .iter()
            .flat_map(|block| &block.events)
            .find(|event| {
                event.local == *local && matches!(event.kind, EventKind::Assign { owner: true })
            })?;
        let name = variable::written_name(local);
        Some((event.number, Error::OverwritesOwner(event.position, name)))
    }
}

impl Graph {
    pub(super) fn new() -> Self {
        Self {
            blocks: vec![Block::default()],
            current: BlockId(0),
            events: 0,
            moves: Vec::new(),
            open: Vec::new(),
            closed: Vec::new(),
        }
    }

    /// How many events there are. An error found while walking happened after that many.
    pub(super) fn events(&self) -> usize {
        self.events
    }

    pub(super) fn current(&self) -> BlockId {
        self.current
    }

    pub(super) fn in_loop(&self) -> bool {
        !self.open.is_empty()
    }

    /// Every variable that was moved, in the order of the moves.
    pub(super) fn moved_locals(&self) -> &[Box<str>] {
        &self.moves
    }

    /// A mark to ask [`Self::moved_since`] about.
    pub(super) fn mark(&self) -> usize {
        self.moves.len()
    }

    /// The variables moved since `mark`, on any path.
    pub(super) fn moved_since(&self, mark: usize) -> Vec<Box<str>> {
        self.moves[mark..].to_vec()
    }

    fn push(&mut self, local: &str, position: Position, kind: EventKind) {
        let number = self.events;
        self.events += 1;
        if matches!(kind, EventKind::Move(_)) {
            self.moves.push(local.into());
        }
        let event = Event {
            local: local.into(),
            position,
            kind,
            number,
        };
        self.blocks[self.current.0].events.push(event);
        self.check_invariants();
    }

    /// The variable `local`, written `name`, is read, borrowed or written to.
    pub(super) fn use_of(&mut self, local: &str, name: &str, position: Position) {
        self.push(local, position, EventKind::Use(name.into()));
    }

    pub(super) fn move_of(&mut self, local: &str, position: Position) {
        self.push(local, position, EventKind::Move(Disposal::Moved));
    }

    /// The variable's value is freed or leaked.
    pub(super) fn dispose(&mut self, local: &str, position: Position, disposal: Disposal) {
        self.push(local, position, EventKind::Move(disposal));
    }

    /// The whole variable gets a new value, so it is not moved any more. `owner` is whether
    /// the value owns memory.
    pub(super) fn assign(&mut self, local: &str, position: Position, owner: bool) {
        self.push(local, position, EventKind::Assign { owner });
    }

    /// The variable `local` comes into being and owns memory.
    pub(super) fn own(&mut self, local: &str, position: Position) {
        self.push(local, position, EventKind::Own);
    }

    /// The variable `local` goes out of reach at `position`, which `leaves` describes.
    pub(super) fn exit(&mut self, local: &str, position: Position, leaves: &'static str) {
        self.push(local, position, EventKind::Exit(leaves));
    }

    /// How many loops the walk is inside.
    pub(super) fn open_loops(&self) -> usize {
        self.open.len()
    }

    /// Whether the code being walked cannot be reached: it follows a jump on every path.
    pub(super) fn is_dead(&self) -> bool {
        self.blocks[self.current.0].dead
    }

    fn start(&mut self, preds: &[BlockId], after_jump: bool) {
        let dead =
            after_jump || (!preds.is_empty() && preds.iter().all(|from| self.blocks[from.0].dead));
        let block = Block {
            events: Vec::new(),
            preds: preds.iter().map(|&from| Edge { from }).collect(),
            after_jump,
            dead,
        };
        self.blocks.push(block);
        self.current = BlockId(self.blocks.len() - 1);
        self.check_invariants();
    }

    /// Starts a block that runs right after `from`, for one side of a branch.
    pub(super) fn branch(&mut self, from: BlockId) {
        self.start(&[from], false);
    }

    /// Starts the block where the paths that end in `ends` meet.
    pub(super) fn join(&mut self, ends: &[BlockId]) {
        self.start(ends, false);
    }

    /// The block after a `return`, `break` or `continue`, which nothing reaches.
    pub(super) fn jump(&mut self) {
        self.start(&[self.current], true);
    }

    /// A `break` of the innermost loop.
    ///
    /// # Panics
    ///
    /// Panics outside a loop.
    pub(super) fn break_loop(&mut self) {
        let current = self.current;
        self.innermost().breaks.push(current);
        self.jump();
    }

    /// A `continue` of the innermost loop.
    ///
    /// # Panics
    ///
    /// Panics outside a loop.
    pub(super) fn continue_loop(&mut self) {
        let current = self.current;
        self.innermost().continues.push(current);
        self.jump();
    }

    fn innermost(&mut self) -> &mut OpenLoop {
        self.open
            .last_mut()
            .expect("`break` and `continue` are only checked inside a loop")
    }

    /// A loop starts here: its condition is next. `locals` is how many locals have been
    /// declared.
    pub(super) fn enter_loop(&mut self, position: Position, locals: usize) {
        let entry = self.current;
        self.open.push(OpenLoop {
            position,
            entry,
            locals,
            condition_end: None,
            breaks: Vec::new(),
            continues: Vec::new(),
        });
        self.branch(entry);
    }

    /// The condition of the loop is done, and its body is next.
    ///
    /// # Panics
    ///
    /// Panics outside a loop.
    pub(super) fn begin_body(&mut self) {
        let condition_end = self.current;
        self.innermost().condition_end = Some(condition_end);
        self.branch(condition_end);
    }

    /// The body of the loop is done, and its step is next: what ends the body and every
    /// `continue` meet here.
    ///
    /// # Panics
    ///
    /// Panics outside a loop.
    pub(super) fn begin_step(&mut self) {
        let body_end = self.current;
        let mut ends = vec![body_end];
        ends.extend(self.innermost().continues.iter().copied());
        self.join(&ends);
    }

    /// The step of the loop is done, and the code after the loop is next: what leaves the
    /// condition and every `break` meet here.
    ///
    /// # Panics
    ///
    /// Panics outside a loop, or if the loop has no body yet.
    pub(super) fn end_loop(&mut self) {
        let back = self.current;
        let finished = self
            .open
            .pop()
            .expect("a loop is ended after it was entered");
        let condition_end = finished
            .condition_end
            .expect("a loop has a body before it ends");
        self.closed.push(ClosedLoop {
            position: finished.position,
            entry: finished.entry,
            locals: finished.locals,
            back,
            number: self.events,
        });
        let mut leaving = vec![condition_end];
        leaving.extend(finished.breaks);
        self.join(&leaving);
    }

    /// Works out what is moved where, and returns the error that comes first, if any, with
    /// the number of events before it.
    pub(super) fn analyze(&self) -> Option<(usize, Error)> {
        let mut found: Option<(usize, Error)> = None;
        let mut report = |number: usize, error: Error| {
            if found.as_ref().is_none_or(|(first, _)| number < *first) {
                found = Some((number, error));
            }
        };
        let mut after: Vec<State> = Vec::with_capacity(self.blocks.len());
        for (index, block) in self.blocks.iter().enumerate() {
            let mut state = if index == 0 {
                State::default()
            } else {
                let preds = block.preds.iter().map(|edge| after[edge.from.0].clone());
                let mut state = State::join(preds);
                state.dead |= block.after_jump || block.preds.is_empty();
                state
            };
            for event in &block.events {
                state.apply(event, &mut report);
            }
            after.push(state);
        }
        for ended in &self.closed {
            if let Some((number, error)) = ended.again(&after, &self.blocks) {
                report(number, error);
            }
        }
        found
    }

    pub(super) fn check_invariants(&self) {
        // the check costs as much as the graph is long, and runs after every call
        if !cfg!(debug_assertions) || self.events > MAX_CHECKED_EVENTS {
            return;
        }
        let count = self.blocks.len();
        assert!(
            self.current.0 < count,
            "the current block is one of the blocks"
        );
        for (index, block) in self.blocks.iter().enumerate() {
            assert!(
                block.preds.iter().all(|edge| edge.from.0 < index),
                "a block only follows blocks made before it"
            );
        }
        let events: Vec<&Event> = self.blocks.iter().flat_map(|block| &block.events).collect();
        assert_eq!(
            events.len(),
            self.events,
            "every event is in one block and counted"
        );
        let mut numbers: Vec<usize> = events.iter().map(|event| event.number).collect();
        numbers.sort_unstable();
        assert!(
            numbers
                .iter()
                .enumerate()
                .all(|(index, number)| index == *number),
            "event numbers are 0, 1, 2 and so on"
        );
        let mut moves: Vec<&Event> = events
            .into_iter()
            .filter(|event| matches!(event.kind, EventKind::Move(_)))
            .collect();
        moves.sort_unstable_by_key(|event| event.number);
        assert!(
            moves.iter().map(|event| &event.local).eq(self.moves.iter()),
            "the log of moves is the moves in order"
        );
        let exists = |block: BlockId| block.0 < count;
        for open in &self.open {
            let sources = open.breaks.iter().chain(&open.continues);
            assert!(
                exists(open.entry) && sources.copied().all(exists),
                "an open loop only names blocks that exist"
            );
        }
        for closed in &self.closed {
            assert!(
                exists(closed.back) && closed.entry.0 < closed.back.0,
                "a loop's entry comes before its back edge"
            );
        }
    }
}

#[cfg(test)]
mod fuzz;
mod states;

#[cfg(test)]
mod tests {
    use super::*;

    fn at(line: u32) -> Position {
        Position { line, col: 1 }
    }

    #[test]
    fn a_use_after_a_move_on_one_path_is_an_error_at_the_join() {
        let mut graph = Graph::new();
        let start = graph.current();
        graph.branch(start);
        graph.move_of("v0_p", at(1));
        let then = graph.current();
        graph.branch(start);
        let otherwise = graph.current();
        graph.join(&[then, otherwise]);
        graph.use_of("v0_p", "p", at(2));
        let (_, error) = graph.analyze().expect("p is moved on one of the paths");
        assert!(
            matches!(error, Error::UseAfterMove(use_at, _, moved) if use_at == at(2) && moved == at(1)),
            "{error:?}"
        );
    }

    #[test]
    fn a_path_that_ends_in_a_jump_adds_nothing_to_the_join() {
        let mut graph = Graph::new();
        let start = graph.current();
        graph.branch(start);
        graph.move_of("v0_p", at(1));
        graph.jump();
        let then = graph.current();
        graph.branch(start);
        let otherwise = graph.current();
        graph.join(&[then, otherwise]);
        graph.use_of("v0_p", "p", at(2));
        assert!(graph.analyze().is_none(), "the move never reaches the use");
    }

    #[test]
    fn code_after_a_jump_is_still_checked() {
        let mut graph = Graph::new();
        graph.move_of("v0_p", at(1));
        graph.jump();
        graph.use_of("v0_p", "p", at(2));
        assert!(graph.analyze().is_some(), "dead code is not exempt");
    }

    #[test]
    fn a_new_value_on_every_path_ends_the_move() {
        let mut graph = Graph::new();
        graph.move_of("v0_p", at(1));
        let start = graph.current();
        graph.branch(start);
        graph.assign("v0_p", at(2), false);
        let then = graph.current();
        graph.branch(start);
        graph.assign("v0_p", at(3), false);
        let otherwise = graph.current();
        graph.join(&[then, otherwise]);
        graph.use_of("v0_p", "p", at(4));
        assert!(graph.analyze().is_none(), "p has a value on both paths");
    }

    #[test]
    fn a_variable_moved_in_a_loop_is_moved_in_it() {
        let mut graph = Graph::new();
        graph.enter_loop(at(1), 1);
        graph.begin_body();
        graph.move_of("v0_p", at(2));
        graph.begin_step();
        graph.end_loop();
        let (_, error) = graph.analyze().expect("the next pass moves it again");
        assert!(matches!(error, Error::MovedInLoop(..)), "{error:?}");
    }

    #[test]
    fn a_variable_declared_in_the_loop_is_new_on_every_pass() {
        let mut graph = Graph::new();
        graph.enter_loop(at(1), 1);
        graph.begin_body();
        graph.move_of("v1_p", at(2));
        graph.begin_step();
        graph.end_loop();
        assert!(
            graph.analyze().is_none(),
            "v1_p is declared after the loop starts"
        );
    }

    #[test]
    fn a_move_before_a_break_stays_out_of_the_next_pass() {
        let mut graph = Graph::new();
        graph.enter_loop(at(1), 1);
        graph.begin_body();
        graph.move_of("v0_p", at(2));
        graph.break_loop();
        graph.begin_step();
        graph.end_loop();
        graph.use_of("v0_p", "p", at(3));
        let (_, error) = graph
            .analyze()
            .expect("the loop can be left after the move");
        assert!(matches!(error, Error::UseAfterMove(..)), "{error:?}");
    }
}
