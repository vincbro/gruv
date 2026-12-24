use std::collections::BTreeSet;

use proptest::prelude::*;

use super::Graph;
use crate::ast::Position;

/// What a body can do, in the shape the checker walks it.
#[derive(Debug, Clone)]
enum Op {
    Use(u8),
    Move(u8),
    Assign(u8),
    If(Vec<Self>, Vec<Self>),
    /// The right side of `&&`: it runs on one of the two paths.
    Maybe(Vec<Self>),
    /// A loop with a condition, which has no jumps, and a body.
    Loop(Vec<Self>, Vec<Self>),
    Break,
    Continue,
    Return,
}

fn ops(depth: u32, with_loops: bool) -> BoxedStrategy<Vec<Op>> {
    let local = 0..4u8;
    let leaf = prop_oneof![
        local.clone().prop_map(Op::Use),
        local.clone().prop_map(Op::Move),
        local.prop_map(Op::Assign),
        Just(Op::Return),
    ]
    .boxed();
    let mut step = leaf.boxed();
    if with_loops {
        step = prop_oneof![step, Just(Op::Break), Just(Op::Continue)].boxed();
    }
    if depth == 0 {
        return prop::collection::vec(step, 0..6).boxed();
    }
    let inner = ops(depth - 1, with_loops);
    let mut nested = prop_oneof![
        (inner.clone(), inner.clone()).prop_map(|(then, otherwise)| Op::If(then, otherwise)),
        inner.clone().prop_map(Op::Maybe),
    ]
    .boxed();
    if with_loops {
        let looped = (inner.clone(), inner).prop_map(|(condition, body)| Op::Loop(condition, body));
        nested = prop_oneof![nested, looped].boxed();
    }
    prop::collection::vec(prop_oneof![3 => step, 1 => nested], 0..6).boxed()
}

fn local(number: u8) -> String {
    format!("v{number}_x")
}

fn position(graph: &Graph) -> Position {
    Position {
        line: u32::try_from(graph.events()).unwrap() + 1,
        col: 1,
    }
}

/// Walks `ops` the way the checker walks a body. `in_body` is whether a `break` has a loop
/// to leave.
fn build(graph: &mut Graph, ops: &[Op], in_body: bool) {
    for op in ops {
        let at = position(graph);
        match op {
            Op::Use(number) => graph.use_of(&local(*number), "x", at),
            Op::Move(number) => graph.move_of(&local(*number), at),
            Op::Assign(number) => graph.assign(&local(*number), at, false),
            Op::If(then, otherwise) => {
                let split = graph.current();
                graph.branch(split);
                build(graph, then, in_body);
                let then_end = graph.current();
                graph.branch(split);
                build(graph, otherwise, in_body);
                let otherwise_end = graph.current();
                graph.join(&[then_end, otherwise_end]);
            }
            Op::Maybe(right) => {
                let left_end = graph.current();
                graph.branch(left_end);
                build(graph, right, in_body);
                let right_end = graph.current();
                graph.join(&[left_end, right_end]);
            }
            Op::Loop(condition, body) => {
                graph.enter_loop(at, 2);
                build(graph, &without_jumps(condition), false);
                graph.begin_body();
                build(graph, body, true);
                graph.begin_step();
                graph.end_loop();
            }
            Op::Break if in_body => graph.break_loop(),
            Op::Continue if in_body => graph.continue_loop(),
            Op::Break | Op::Continue => {}
            Op::Return => graph.jump(),
        }
        graph.check_invariants();
    }
}

/// `ops` without the jumps that an expression cannot hold, at any depth.
fn without_jumps(ops: &[Op]) -> Vec<Op> {
    ops.iter()
        .filter(|op| !matches!(op, Op::Break | Op::Continue | Op::Return))
        .map(|op| match op {
            Op::If(then, otherwise) => Op::If(without_jumps(then), without_jumps(otherwise)),
            Op::Maybe(right) => Op::Maybe(without_jumps(right)),
            Op::Loop(..) => Op::Maybe(Vec::new()),
            other => other.clone(),
        })
        .collect()
}

/// One way through a body, as the plain model sees it.
#[derive(Debug, Clone)]
struct Path {
    moved: BTreeSet<u8>,
    dead: bool,
}

/// Where paths meet: the ones that can be reached, or all of them if none can.
fn meet(paths: Vec<Path>) -> Vec<Path> {
    if paths.iter().any(|path| !path.dead) {
        paths.into_iter().filter(|path| !path.dead).collect()
    } else {
        paths
    }
}

/// Runs a body without loops along every path, and says whether some path uses a variable
/// that it moved, which is what the analysis has to find.
fn model(ops: &[Op], mut paths: Vec<Path>, wrong: &mut bool) -> Vec<Path> {
    for op in ops {
        paths = match op {
            Op::Use(number) => {
                *wrong |= paths.iter().any(|path| path.moved.contains(number));
                paths
            }
            Op::Move(number) => paths
                .into_iter()
                .map(|mut path| {
                    path.moved.insert(*number);
                    path
                })
                .collect(),
            Op::Assign(number) => paths
                .into_iter()
                .map(|mut path| {
                    path.moved.remove(number);
                    path
                })
                .collect(),
            Op::If(then, otherwise) => {
                let mut met = model(then, paths.clone(), wrong);
                met.extend(model(otherwise, paths, wrong));
                meet(met)
            }
            Op::Maybe(right) => {
                let mut met = model(right, paths.clone(), wrong);
                met.extend(paths);
                meet(met)
            }
            Op::Return => paths
                .into_iter()
                .map(|path| Path { dead: true, ..path })
                .collect(),
            Op::Loop(..) | Op::Break | Op::Continue => {
                unreachable!("the model is only given bodies without loops")
            }
        };
    }
    paths
}

fn has_loop(ops: &[Op]) -> bool {
    ops.iter().any(|op| match op {
        Op::Loop(..) | Op::Break | Op::Continue => true,
        Op::If(then, otherwise) => has_loop(then) || has_loop(otherwise),
        Op::Maybe(right) => has_loop(right),
        _ => false,
    })
}

proptest! {
    #[test]
    fn any_walk_keeps_the_invariants_and_can_be_analyzed(body in ops(3, true)) {
        let mut graph = Graph::new();
        build(&mut graph, &body, false);
        graph.check_invariants();
        drop(graph.analyze());
    }

    #[test]
    fn without_loops_the_analysis_finds_what_the_paths_do(body in ops(3, false)) {
        prop_assume!(!has_loop(&body));
        let mut graph = Graph::new();
        build(&mut graph, &body, false);
        let start = Path { moved: BTreeSet::new(), dead: false };
        let mut wrong = false;
        model(&body, vec![start], &mut wrong);
        prop_assert_eq!(graph.analyze().is_some(), wrong, "{:?}", body);
    }
}
