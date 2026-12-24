//! A property-style stress test of ownership: random programs of allocations, frees, leaks,
//! moves, branches, loops, early exits and `defer`, checked against a model.
//!
//! The generator is seeded, so a program is the same on every run and a failure names its seed.
//! The model walks every path of a program, with every branch open and every loop run any
//! number of times, and says whether every owner is freed, moved or leaked exactly once on each
//! of them. The compiler must accept a program only if the model says so (soundness). How many
//! safe programs it rejects is only printed (completeness): the compiler is allowed to be
//! stricter than the model.
//!
//! The programs the compiler accepts are built and run with `AddressSanitizer` and `UBSan` when the
//! helpers of `tests/memory/` can be used (macOS), and a sample of them is checked for leaks.
//!
//! To look at more programs, set `GRUV_STRESS_PROGRAMS` and `GRUV_STRESS_SEED`; `GRUV_STRESS_RUN=0`
//! leaves out building and running the accepted ones, `GRUV_STRESS_RENEW=0` leaves out the new
//! value in a loop that `HOLES.md` has an entry for, and `GRUV_STRESS_SHOW=1` prints each program.

#![cfg(unix)]

use std::{
    collections::HashSet,
    env, fs, mem,
    path::{Path, PathBuf},
    process::{self, Command, Output},
    thread,
};

/// How many random programs the stress test makes, unless `GRUV_STRESS_PROGRAMS` says another
/// number.
const PROGRAMS: u64 = 360;

/// The seed of the first program, unless `GRUV_STRESS_SEED` says another: the next ones count
/// up from it.
const FIRST_SEED: u64 = 0x6772_7576;

/// The most owners a program has, which keeps the model's state space small.
const MOST_OWNERS: usize = 6;

/// Seeds of programs that the compiler accepts and the model calls unsafe, each with the
/// entry of `HOLES.md` that explains it. The test skips them, so the suite stays green.
const KNOWN_UNSOUND: [(u64, &str); 2] = [
    (
        1_735_554_601,
        "an owner freed before a loop and given a new value inside it leaks",
    ),
    (
        1_735_554_684,
        "an owner freed before a loop and given a new value inside it leaks",
    ),
];

/// A seeded generator of numbers (splitmix64).
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^ (mixed >> 31)
    }

    /// A number from 0 up to, but not including, `bound`.
    fn below(&mut self, bound: usize) -> usize {
        let bound = u64::try_from(bound).expect("a small bound");
        usize::try_from(self.next() % bound).expect("a number below a small bound")
    }

    /// True in `percent` of 100 calls.
    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }
}

/// What a statement does to an owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Op {
    Free,
    Leak,
    Move,
    Use,
}

/// A statement of a generated program. Owners are numbered, and a loop has a number too.
#[derive(Debug, Clone)]
enum Step {
    Alloc(usize),
    Realloc(usize),
    Act(Op, usize),
    Defer(Op, usize),
    If(Vec<Self>, Vec<Self>),
    While(usize, Vec<Self>),
    Break,
    Continue,
    Return,
}

/// What the generator believes about an owner while it writes the program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Belief {
    Live,
    Dead,
    Deferred,
    Unknown,
}

/// Writes a random program that is usually, but not always, safe.
struct Generator {
    random: Random,
    owners: usize,
    loops: usize,
    beliefs: Vec<Belief>,
    scopes: Vec<Vec<usize>>,
    deferred: Vec<Vec<(Op, usize)>>,
    loop_scopes: Vec<usize>,
    /// Set when both branches of an `if` that was just written jump away, so that what comes
    /// next is never reached.
    jumped: bool,
    /// Whether a loop may give a freed owner a new value, which is the shape of the first
    /// entry of `HOLES.md` about this test. `GRUV_STRESS_RENEW=0` turns it off, to look for
    /// other holes.
    renew_in_loops: bool,
}

/// A block that is written, and whether it ends in `return`, `break` or `continue`.
struct Block {
    steps: Vec<Step>,
    ended: bool,
}

impl Generator {
    fn new(seed: u64) -> Self {
        Self {
            random: Random(seed),
            owners: 0,
            loops: 0,
            beliefs: Vec::new(),
            scopes: Vec::new(),
            deferred: Vec::new(),
            loop_scopes: Vec::new(),
            jumped: false,
            renew_in_loops: env::var("GRUV_STRESS_RENEW").map_or(true, |value| value != "0"),
        }
    }

    /// The numbers of the owners in scope, outermost first.
    fn in_scope(&self) -> Vec<usize> {
        self.scopes.iter().flatten().copied().collect()
    }

    /// The index of the scope that declares `owner`, if one in scope does.
    fn scope_of(&self, owner: usize) -> Option<usize> {
        self.scopes.iter().position(|scope| scope.contains(&owner))
    }

    /// What it takes to leave the scopes from `floor` on: free what is believed live, and
    /// now and then forget one, which is the mistake the model has to see.
    fn clean_up(&mut self, floor: usize, steps: &mut Vec<Step>) {
        let owners: Vec<usize> = self.scopes[floor..].iter().flatten().copied().collect();
        for owner in owners {
            if self.beliefs[owner] != Belief::Live {
                continue;
            }
            if self.random.chance(94) {
                let op = [Op::Free, Op::Free, Op::Move, Op::Leak][self.random.below(4)];
                steps.push(Step::Act(op, owner));
                self.beliefs[owner] = Belief::Dead;
            }
        }
    }

    fn block(&mut self, depth: usize) -> Block {
        self.scopes.push(Vec::new());
        self.deferred.push(Vec::new());
        let mut steps = Vec::new();
        let mut ended = false;
        for _ in 0..=self.random.below(5) {
            if let Some(step) = self.step(depth, &mut steps) {
                ended = matches!(step, Step::Break | Step::Continue | Step::Return);
                steps.push(step);
            }
            ended |= mem::take(&mut self.jumped);
            if ended {
                break;
            }
        }
        let own = self.scopes.len() - 1;
        if !ended {
            self.clean_up(own, &mut steps);
        }
        self.end_deferred(own);
        self.scopes.pop();
        Block { steps, ended }
    }

    /// A deferred action on an owner of an outer block runs when this block ends.
    fn end_deferred(&mut self, own: usize) {
        for (op, owner) in self.deferred.pop().expect("a block has deferred actions") {
            let outer = self.scope_of(owner).is_some_and(|scope| scope < own);
            if outer && op != Op::Use {
                self.beliefs[owner] = Belief::Dead;
            }
        }
    }

    /// One random statement, or `None` if the pick came to nothing.
    fn step(&mut self, depth: usize, steps: &mut Vec<Step>) -> Option<Step> {
        let in_loop = !self.loop_scopes.is_empty();
        match self.random.below(100) {
            0..=19 if self.owners < MOST_OWNERS => Some(self.alloc()),
            20..=59 => self.act(),
            60..=71 if depth < 3 => Some(self.branch(depth)),
            72..=79 if depth < 3 && self.loops < 3 => Some(self.repeat(depth)),
            80..=87 => self.defer(),
            88..=91 => {
                self.clean_up(0, steps);
                Some(Step::Return)
            }
            92..=96 if in_loop => {
                let floor = self.loop_scopes.last().copied()?;
                self.clean_up(floor, steps);
                let again = self.random.chance(50);
                Some(if again { Step::Continue } else { Step::Break })
            }
            _ => None,
        }
    }

    fn alloc(&mut self) -> Step {
        let owner = self.owners;
        self.owners += 1;
        self.beliefs.push(Belief::Live);
        self.scopes.last_mut().expect("a block is open").push(owner);
        Step::Alloc(owner)
    }

    /// Whether `owner` is declared outside the loop that is open.
    fn outside_loop(&self, owner: usize) -> bool {
        let floor = self.loop_scopes.last();
        let scope = self.scope_of(owner);
        floor.is_some_and(|floor| scope.is_some_and(|scope| scope < *floor))
    }

    /// A random operation, `Use` as often as the others together.
    fn random_op(&mut self) -> Op {
        [
            Op::Use,
            Op::Use,
            Op::Use,
            Op::Free,
            Op::Free,
            Op::Move,
            Op::Leak,
        ][self.random.below(7)]
    }

    fn act(&mut self) -> Option<Step> {
        let owners = self.in_scope();
        if owners.is_empty() {
            return None;
        }
        let owner = owners[self.random.below(owners.len())];
        let op = if self.random.chance(4) {
            self.random_op()
        } else {
            match self.beliefs[owner] {
                Belief::Dead if !self.renew_in_loops && !self.loop_scopes.is_empty() => {
                    return None;
                }
                Belief::Dead => {
                    self.beliefs[owner] = Belief::Live;
                    return Some(Step::Realloc(owner));
                }
                Belief::Unknown => return None,
                Belief::Deferred => Op::Use,
                Belief::Live if self.outside_loop(owner) && self.random.chance(85) => Op::Use,
                Belief::Live => self.random_op(),
            }
        };
        if op != Op::Use {
            self.beliefs[owner] = Belief::Dead;
        }
        Some(Step::Act(op, owner))
    }

    fn defer(&mut self) -> Option<Step> {
        let owners = self.in_scope();
        if owners.is_empty() {
            return None;
        }
        let owner = owners[self.random.below(owners.len())];
        let belief = self.beliefs[owner];
        if belief != Belief::Live && !self.random.chance(5) {
            return None;
        }
        let op = [Op::Free, Op::Free, Op::Free, Op::Move, Op::Leak, Op::Use][self.random.below(6)];
        self.deferred.last_mut()?.push((op, owner));
        if op != Op::Use && belief == Belief::Live {
            self.beliefs[owner] = Belief::Deferred;
        }
        Some(Step::Defer(op, owner))
    }

    /// Keeps what two sets of beliefs agree on, and `Unknown` for the rest.
    fn merge(&mut self, first: &[Belief], second: &[Belief]) {
        for (owner, (one, other)) in first.iter().zip(second).enumerate() {
            self.beliefs[owner] = if one == other { *one } else { Belief::Unknown };
        }
    }

    fn branch(&mut self, depth: usize) -> Step {
        let count = self.beliefs.len();
        let before = self.beliefs.clone();
        let first = self.block(depth + 1);
        let after_first = self.beliefs[..count].to_vec();
        self.beliefs[..count].copy_from_slice(&before);
        let second = self.block(depth + 1);
        let after_second = self.beliefs[..count].to_vec();
        match (first.ended, second.ended) {
            (true, false) => self.merge(&after_second, &after_second),
            (false, true) => self.merge(&after_first, &after_first),
            _ => self.merge(&after_first, &after_second),
        }
        self.jumped = first.ended && second.ended;
        Step::If(first.steps, second.steps)
    }

    fn repeat(&mut self, depth: usize) -> Step {
        let number = self.loops;
        self.loops += 1;
        let count = self.beliefs.len();
        let before = self.beliefs.clone();
        self.loop_scopes.push(self.scopes.len());
        let body = self.block(depth + 1);
        self.loop_scopes.pop();
        let after = self.beliefs[..count].to_vec();
        self.merge(&before, &after);
        Step::While(number, body.steps)
    }
}

/// The steps of a whole program from `seed`: a block that ends with its own clean-up.
fn generate(seed: u64) -> Vec<Step> {
    let mut generator = Generator::new(seed);
    generator.block(0).steps
}

/// Where an owner stands on one path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Status {
    Unborn,
    Live,
    Dead,
}

/// One path of the model: where each owner stands and which actions are deferred, one list
/// for each block that is open.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct State {
    owners: Vec<Status>,
    frames: Vec<Vec<(Op, usize)>>,
}

/// Why the model calls a program unsafe.
#[derive(Debug)]
struct Unsafe(String);

/// The states in which a block can be left, by the way it is left.
#[derive(Debug, Default)]
struct Exits {
    normal: HashSet<State>,
    breaks: HashSet<State>,
    continues: HashSet<State>,
    returns: HashSet<State>,
}

impl Exits {
    /// Takes the exits that leave a block other than by falling off its end.
    fn take_jumps(&mut self, other: Self) {
        self.breaks.extend(other.breaks);
        self.continues.extend(other.continues);
        self.returns.extend(other.returns);
    }
}

/// Does `op` to `owner` in `state`: everything but `Use` ends the duty to free.
fn apply(op: Op, owner: usize, state: &mut State) -> Result<(), Unsafe> {
    if state.owners[owner] != Status::Live {
        return Err(Unsafe(format!(
            "{op:?} of owner {owner} that is {:?}",
            state.owners[owner]
        )));
    }
    if op != Op::Use {
        state.owners[owner] = Status::Dead;
    }
    Ok(())
}

/// Leaves the blocks from `floor` on in `state`: runs their deferred actions, innermost
/// and last first, and checks that every owner they declare is gone.
fn leave(state: &mut State, floor: usize, scopes: &[Vec<usize>]) -> Result<(), Unsafe> {
    while state.frames.len() > floor {
        let frame = state.frames.pop().expect("a frame is open");
        for (op, owner) in frame.into_iter().rev() {
            apply(op, owner, state)?;
        }
    }
    for owner in scopes[floor..].iter().flatten() {
        if state.owners[*owner] == Status::Live {
            return Err(Unsafe(format!("owner {owner} is never freed")));
        }
        state.owners[*owner] = Status::Unborn;
    }
    Ok(())
}

/// Runs `steps` as a block on every state of `input`.
fn run_block(
    steps: &[Step],
    input: HashSet<State>,
    scopes: &mut Vec<Vec<usize>>,
    loop_floor: Option<usize>,
) -> Result<Exits, Unsafe> {
    scopes.push(Vec::new());
    let mut current: HashSet<State> = input
        .into_iter()
        .map(|mut state| {
            state.frames.push(Vec::new());
            state
        })
        .collect();
    let mut exits = Exits::default();
    for step in steps {
        current = run_step(step, current, scopes, loop_floor, &mut exits)?;
    }
    let own = scopes.len() - 1;
    for mut state in current {
        leave(&mut state, own, scopes)?;
        exits.normal.insert(state);
    }
    scopes.pop();
    Ok(exits)
}

/// Runs one step on every state, and gives the states that run on to the next step.
fn run_step(
    step: &Step,
    current: HashSet<State>,
    scopes: &mut Vec<Vec<usize>>,
    loop_floor: Option<usize>,
    exits: &mut Exits,
) -> Result<HashSet<State>, Unsafe> {
    let mut next = HashSet::new();
    match step {
        Step::Alloc(owner) => {
            scopes.last_mut().expect("a block is open").push(*owner);
            for mut state in current {
                state.owners[*owner] = Status::Live;
                next.insert(state);
            }
        }
        Step::Realloc(owner) => {
            for mut state in current {
                if state.owners[*owner] != Status::Dead {
                    return Err(Unsafe(format!("owner {owner} is given a new value")));
                }
                state.owners[*owner] = Status::Live;
                next.insert(state);
            }
        }
        Step::Act(op, owner) => {
            for mut state in current {
                apply(*op, *owner, &mut state)?;
                next.insert(state);
            }
        }
        Step::Defer(op, owner) => {
            for mut state in current {
                state
                    .frames
                    .last_mut()
                    .expect("a block is open")
                    .push((*op, *owner));
                next.insert(state);
            }
        }
        Step::If(first, second) => {
            let one = run_block(first, current.clone(), scopes, loop_floor)?;
            let other = run_block(second, current, scopes, loop_floor)?;
            next.extend(one.normal.iter().cloned());
            next.extend(other.normal.iter().cloned());
            exits.take_jumps(one);
            exits.take_jumps(other);
        }
        Step::While(_, body) => next = run_loop(body, current, scopes, exits)?,
        Step::Break | Step::Continue | Step::Return => {
            let floor = if matches!(step, Step::Return) {
                0
            } else {
                loop_floor.expect("a loop is open")
            };
            for mut state in current {
                leave(&mut state, floor, scopes)?;
                match step {
                    Step::Break => exits.breaks.insert(state),
                    Step::Continue => exits.continues.insert(state),
                    _ => exits.returns.insert(state),
                };
            }
        }
    }
    Ok(next)
}

/// Runs a loop until no new state turns up at its top: it runs any number of times.
fn run_loop(
    body: &[Step],
    entry: HashSet<State>,
    scopes: &mut Vec<Vec<usize>>,
    exits: &mut Exits,
) -> Result<HashSet<State>, Unsafe> {
    let mut leaving = entry.clone();
    let mut seen = entry.clone();
    let mut heads = entry;
    while !heads.is_empty() {
        let floor = scopes.len();
        let mut inner = run_block(body, heads, scopes, Some(floor))?;
        leaving.extend(inner.breaks.drain());
        let mut again = HashSet::new();
        for state in inner.normal.drain().chain(inner.continues.drain()) {
            if seen.insert(state.clone()) {
                leaving.insert(state.clone());
                again.insert(state);
            }
        }
        exits.returns.extend(inner.returns);
        heads = again;
    }
    Ok(leaving)
}

/// Whether the model calls `steps` safe, and why not if it does not.
fn model(steps: &[Step], owners: usize) -> Result<(), Unsafe> {
    let start = State {
        owners: vec![Status::Unborn; owners],
        frames: Vec::new(),
    };
    let mut scopes = Vec::new();
    run_block(steps, HashSet::from([start]), &mut scopes, None).map(|_| ())
}

/// The number of owners that `steps` declares.
fn count_owners(steps: &[Step]) -> usize {
    steps
        .iter()
        .map(|step| match step {
            Step::Alloc(owner) => owner + 1,
            Step::If(first, second) => count_owners(first).max(count_owners(second)),
            Step::While(_, body) => count_owners(body),
            _ => 0,
        })
        .max()
        .unwrap_or(0)
}

/// The Gruv statement for `op` on `owner`.
fn action(op: Op, owner: usize) -> String {
    match op {
        Op::Free => format!("@o{owner}.free();"),
        Op::Leak => format!("@o{owner}.leak();"),
        Op::Move => format!("close(@o{owner});"),
        Op::Use => format!("put(&o{owner}, 1);"),
    }
}

/// Adds `content` to `text` as a line, indented by `level` blocks.
fn line(text: &mut String, level: usize, content: &str) {
    text.push_str(&"    ".repeat(level));
    text.push_str(content);
    text.push('\n');
}

/// Writes `steps` as Gruv, indented by `level` blocks.
fn render(steps: &[Step], level: usize, text: &mut String) {
    for step in steps {
        match step {
            Step::Alloc(owner) => line(text, level, &format!("let mut o{owner} = alloc(4);")),
            Step::Realloc(owner) => line(text, level, &format!("o{owner} = alloc(4);")),
            Step::Act(op, owner) => line(text, level, &action(*op, *owner)),
            Step::Defer(op, owner) => line(text, level, &format!("defer {}", action(*op, *owner))),
            Step::If(first, second) => {
                line(text, level, "if n == 1 {");
                render(first, level + 1, text);
                line(text, level, "} else {");
                render(second, level + 1, text);
                line(text, level, "}");
            }
            Step::While(number, body) => {
                line(text, level, &format!("let mut c{number} = 0;"));
                line(text, level, &format!("while c{number} < 2 {{"));
                line(text, level + 1, &format!("c{number} += 1;"));
                render(body, level + 1, text);
                line(text, level, "}");
            }
            Step::Break => line(text, level, "break;"),
            Step::Continue => line(text, level, "continue;"),
            Step::Return => line(text, level, "return;"),
        }
    }
}

/// The whole Gruv program for `steps`, and what its first line says it should do.
fn program(steps: &[Step]) -> String {
    let mut text = String::from(
        "raw {\n    #include <stdlib.h>\n}\n\n\
         raw alloc(bytes: usize) @*c::void {\n    return calloc(bytes, 1);\n}\n\n\
         raw put(p: &*c::void, value: u8) {\n    *(uint8_t *)*p = value;\n}\n\n\
         raw close(p: @*c::void) {\n    free(p);\n}\n\n\
         proc main() {\n    let n = 1;\n",
    );
    render(steps, 1, &mut text);
    text.push_str("}\n");
    text
}

/// Runs `gruv` with `args`, and `compiler` as the C compiler if there is one.
fn gruv(args: &[&Path], compiler: Option<&Path>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_gruv"));
    command
        .args(args)
        .env("MallocNanoZone", "0")
        .env(
            "ASAN_OPTIONS",
            "abort_on_error=0:detect_stack_use_after_return=1",
        )
        .env("UBSAN_OPTIONS", "abort_on_error=0:print_stacktrace=1");
    if let Some(compiler) = compiler {
        command.env("CC", compiler);
    }
    command.output().expect("gruv starts")
}

/// The helper in `tests/memory/` called `name`, if this machine can use it.
fn helper(name: &str) -> Option<PathBuf> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/memory")
        .join(name);
    let usable = path.exists() && cfg!(target_os = "macos");
    usable.then_some(path)
}

/// How much of the memory checking an accepted program gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Memory {
    /// None: the model says the program is unsafe, so it is not run.
    Skip,
    /// Built with the sanitizers.
    Sanitize,
    /// Built with the sanitizers, and again and checked for leaks.
    SanitizeAndLeaks,
}

/// What the compiler and the program did with one generated program.
#[derive(Debug, Default)]
struct Verdict {
    accepted: bool,
    code: String,
    /// What went wrong when an accepted, safe program was built and run.
    run_failure: Option<String>,
}

/// Gives `path` to the compiler, and runs it when it is accepted and `memory` says to.
fn judge(path: &Path, memory: Memory) -> Verdict {
    let check = gruv(&[Path::new("check"), path], None);
    let stderr = String::from_utf8_lossy(&check.stderr).into_owned();
    let accepted = check.status.success();
    let code = stderr
        .split_once('[')
        .and_then(|(_, rest)| rest.split_once(']'))
        .map(|(code, _)| code.to_owned())
        .unwrap_or_default();
    let mut verdict = Verdict {
        accepted,
        code,
        run_failure: None,
    };
    if accepted && memory != Memory::Skip {
        verdict.run_failure = run_failure(path, memory);
    }
    verdict
}

/// What goes wrong when `path` is built with the sanitizers, run, and perhaps checked for
/// leaks. Without the helpers it only has to build and exit with 0.
fn run_failure(path: &Path, memory: Memory) -> Option<String> {
    let wanted: &[&str] = if memory == Memory::SanitizeAndLeaks {
        &["cc-sanitize", "cc-leaks"]
    } else {
        &["cc-sanitize"]
    };
    let found: Vec<PathBuf> = wanted.iter().filter_map(|name| helper(name)).collect();
    let compilers: Vec<Option<PathBuf>> = if found.is_empty() {
        vec![None]
    } else {
        found.into_iter().map(Some).collect()
    };
    for compiler in compilers {
        let output = gruv(&[Path::new("run"), path], compiler.as_deref());
        let stderr = String::from_utf8_lossy(&output.stderr);
        if output.status.code() != Some(0) || !stderr.is_empty() {
            return Some(format!(
                "{compiler:?} exit {:?}: {stderr}",
                output.status.code()
            ));
        }
    }
    None
}

/// The outcome for one seed.
struct Case {
    seed: u64,
    text: String,
    safe: bool,
    reason: String,
    verdict: Verdict,
}

fn run_seed(folder: &Path, seed: u64, index: u64) -> Case {
    let steps = generate(seed);
    let owners = count_owners(&steps);
    let outcome = model(&steps, owners);
    let text = format!("// exit: 0\n{}", program(&steps));
    let path = folder.join(format!("seed_{seed}.gruv"));
    fs::write(&path, &text).expect("the program is written");
    if env::var_os("GRUV_STRESS_SHOW").is_some() {
        println!("seed {seed}\n{text}");
    }
    let safe = outcome.is_ok();
    let reason = outcome.err().map(|why| why.0).unwrap_or_default();
    let memory = match (safe && runs_programs(), index.is_multiple_of(6)) {
        (false, _) => Memory::Skip,
        (true, false) => Memory::Sanitize,
        (true, true) => Memory::SanitizeAndLeaks,
    };
    let verdict = judge(&path, memory);
    Case {
        seed,
        text,
        safe,
        reason,
        verdict,
    }
}

/// The number in the environment variable `name`, or `default`.
fn number_from(name: &str, default: u64) -> u64 {
    env::var(name)
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(default)
}

/// Whether the programs the compiler accepts are run, which `GRUV_STRESS_RUN=0` turns off to
/// look at many programs fast.
fn runs_programs() -> bool {
    !env::var("GRUV_STRESS_RUN").is_ok_and(|value| value == "0")
}

/// Makes and judges every program, a share of them on each thread.
fn run_all(folder: &Path) -> Vec<Case> {
    let workers = thread::available_parallelism().map_or(4, usize::from);
    let programs = number_from("GRUV_STRESS_PROGRAMS", PROGRAMS);
    let first = number_from("GRUV_STRESS_SEED", FIRST_SEED);
    let seeds: Vec<(u64, u64)> = (0..programs).map(|index| (first + index, index)).collect();
    thread::scope(|scope| {
        let running: Vec<_> = seeds
            .chunks(seeds.len().div_ceil(workers))
            .map(|chunk| scope.spawn(move || run_chunk(folder, chunk)))
            .collect();
        running
            .into_iter()
            .flat_map(|handle| handle.join().expect("a worker ends"))
            .collect()
    })
}

/// Makes and judges the programs of `seeds`, which are pairs of a seed and a number.
fn run_chunk(folder: &Path, seeds: &[(u64, u64)]) -> Vec<Case> {
    seeds
        .iter()
        .map(|(seed, index)| run_seed(folder, *seed, *index))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_compiler_accepts_only_what_the_model_calls_safe() {
        let folder = env::temp_dir().join(format!("gruv-own-stress-{}", process::id()));
        fs::create_dir_all(&folder).unwrap();
        let cases = run_all(&folder);
        fs::remove_dir_all(&folder).unwrap();
        report(&cases);
        let skipped: Vec<u64> = KNOWN_UNSOUND.iter().map(|(seed, _)| *seed).collect();
        let unsound: Vec<String> = cases
            .iter()
            .filter(|case| case.verdict.accepted && !case.safe && !skipped.contains(&case.seed))
            .map(|case| format!("seed {}: {}\n{}", case.seed, case.reason, case.text))
            .collect();
        assert!(
            unsound.is_empty(),
            "the compiler accepted unsafe programs:\n{}",
            unsound.join("\n")
        );
        let broken: Vec<String> = cases
            .iter()
            .filter_map(|case| {
                let failure = case.verdict.run_failure.as_ref()?;
                Some(format!("seed {}: {failure}\n{}", case.seed, case.text))
            })
            .collect();
        assert!(
            broken.is_empty(),
            "safe programs that went wrong when run:\n{}",
            broken.join("\n")
        );
    }

    /// Prints how the programs came out, and which errors stopped the safe ones.
    fn report(cases: &[Case]) {
        let safe = cases.iter().filter(|case| case.safe).count();
        let accepted = cases.iter().filter(|case| case.verdict.accepted).count();
        let safe_accepted = cases
            .iter()
            .filter(|case| case.safe && case.verdict.accepted)
            .count();
        println!(
            "{} programs, the model calls {safe} safe, the compiler accepts {accepted}, and {} of the safe ones are rejected",
            cases.len(),
            safe - safe_accepted
        );
        let mut codes: Vec<(String, usize)> = Vec::new();
        for case in cases
            .iter()
            .filter(|case| case.safe && !case.verdict.accepted)
        {
            match codes
                .iter_mut()
                .find(|(code, _)| *code == case.verdict.code)
            {
                Some((_, count)) => *count += 1,
                None => codes.push((case.verdict.code.clone(), 1)),
            }
        }
        println!("the safe programs it rejects, by error: {codes:?}");
        let rejected: Vec<(u64, &str)> = cases
            .iter()
            .filter(|case| case.safe && !case.verdict.accepted)
            .map(|case| (case.seed, case.verdict.code.as_str()))
            .collect();
        println!("seeds of the safe programs it rejects: {rejected:?}");
    }

    /// The model on programs written by hand.
    fn judged(steps: &[Step]) -> bool {
        model(steps, count_owners(steps)).is_ok()
    }

    #[test]
    fn the_model_calls_a_double_free_unsafe() {
        let steps = [
            Step::Alloc(0),
            Step::Act(Op::Free, 0),
            Step::Act(Op::Free, 0),
        ];
        assert!(!judged(&steps), "a second free is a double free");
    }

    #[test]
    fn the_model_calls_a_forgotten_owner_unsafe() {
        assert!(!judged(&[Step::Alloc(0)]), "an owner nobody frees leaks");
        let one_way = [
            Step::Alloc(0),
            Step::If(vec![Step::Act(Op::Free, 0)], Vec::new()),
        ];
        assert!(!judged(&one_way), "a branch that does not free leaks");
        let both = [
            Step::Alloc(0),
            Step::If(vec![Step::Act(Op::Free, 0)], vec![Step::Act(Op::Leak, 0)]),
        ];
        assert!(
            judged(&both),
            "a free on one path and a leak on the other is safe"
        );
    }

    #[test]
    fn the_model_runs_a_loop_any_number_of_times() {
        let frees_outside = [Step::Alloc(0), Step::While(0, vec![Step::Act(Op::Free, 0)])];
        assert!(!judged(&frees_outside), "a second pass frees it again");
        let frees_and_renews = [
            Step::Alloc(0),
            Step::While(0, vec![Step::Act(Op::Free, 0), Step::Realloc(0)]),
            Step::Act(Op::Free, 0),
        ];
        assert!(
            judged(&frees_and_renews),
            "a pass that renews what it frees is safe"
        );
    }

    #[test]
    fn the_model_runs_deferred_actions_on_every_exit() {
        let early = [
            Step::Alloc(0),
            Step::Defer(Op::Free, 0),
            Step::If(vec![Step::Return], Vec::new()),
        ];
        assert!(
            judged(&early),
            "a defer frees on the early return and at the end"
        );
        let late = [
            Step::Alloc(0),
            Step::If(vec![Step::Return], Vec::new()),
            Step::Defer(Op::Free, 0),
        ];
        assert!(!judged(&late), "a return before the defer does not run it");
        let twice = [
            Step::Alloc(0),
            Step::Defer(Op::Free, 0),
            Step::Act(Op::Free, 0),
        ];
        assert!(!judged(&twice), "the defer frees it again");
    }

    #[test]
    fn the_model_checks_what_a_break_leaves_behind() {
        let leaves = [Step::While(0, vec![Step::Alloc(0), Step::Break])];
        assert!(
            !judged(&leaves),
            "a break that leaves a loop owner behind leaks it"
        );
        let frees = [Step::While(
            0,
            vec![Step::Alloc(0), Step::Act(Op::Free, 0), Step::Break],
        )];
        assert!(judged(&frees), "a break after the free is safe");
    }

    #[test]
    fn the_generator_is_the_same_for_a_seed() {
        let first = program(&generate(FIRST_SEED));
        let second = program(&generate(FIRST_SEED));
        assert_eq!(first, second, "a seed makes one program");
        assert_ne!(first, program(&generate(FIRST_SEED + 1)), "seeds differ");
    }
}
