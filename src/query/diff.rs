//! What a change did to the guarantees of a program: the `diff` query.
//!
//! Two programs that both pass the check are compared by what they promise, not by their
//! text. Items are matched by `module::name`. A `raw` block has no name, so it is matched by
//! what it says, and named by its place in its file.

use std::{cmp::Ordering, collections::BTreeMap, fmt};

use super::{Analysis, Diagnostic, Source};
use crate::{
    ast::{self, Expr, ExprKind, Kind, Stmt, StmtKind, Visibility},
    check::ir::Mode,
    driver::Loaded,
};

/// The kind of one change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum ChangeKind {
    ItemAdded,
    ItemRemoved,
    RawAdded,
    RawRemoved,
    CopyAdded,
    CopyRemoved,
    FuncBecameProc,
    ProcBecameFunc,
    FreezeAdded,
    FreezeRemoved,
    LeakAdded,
    LeakRemoved,
    TryAdded,
    TryRemoved,
    ParamChanged,
    SignatureChanged,
    VisibilityChanged,
}

impl ChangeKind {
    /// The name of the kind in the output.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::RawAdded => "raw_added",
            Self::RawRemoved => "raw_removed",
            Self::CopyAdded => "copy_added",
            Self::CopyRemoved => "copy_removed",
            Self::FuncBecameProc => "func_became_proc",
            Self::ProcBecameFunc => "proc_became_func",
            Self::FreezeAdded => "freeze_added",
            Self::FreezeRemoved => "freeze_removed",
            Self::LeakAdded => "leak_added",
            Self::LeakRemoved => "leak_removed",
            Self::TryAdded => "try_added",
            Self::TryRemoved => "try_removed",
            Self::ParamChanged => "param_changed",
            Self::SignatureChanged => "signature_changed",
            Self::ItemAdded => "item_added",
            Self::ItemRemoved => "item_removed",
            Self::VisibilityChanged => "visibility_changed",
        }
    }
}

/// One thing a change did to the guarantees.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Change {
    pub(crate) kind: ChangeKind,
    /// `module::name`, or `module::raw#N` for the `N`th unnamed `raw { }` block of a file.
    pub(crate) item: String,
    /// The file of the new program, or of the old one for something that was removed.
    pub(crate) file: Box<str>,
    pub(crate) line: u32,
    pub(crate) detail: String,
}

impl fmt::Display for Change {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self {
            kind,
            item,
            file,
            line,
            detail,
        } = self;
        write!(f, "{file}:{line}: {} {item}: {detail}", kind.as_str())
    }
}

/// What the guarantees of a program are made of.
#[derive(Debug, Default)]
struct Facts {
    procs: BTreeMap<String, ProcFacts>,
    structs: BTreeMap<String, StructFacts>,
    /// The unnamed `raw { }` blocks, in file order.
    raws: Vec<RawFacts>,
}

#[derive(Debug)]
struct ProcFacts {
    /// `module::name` as shown.
    item: String,
    kind: Kind,
    visibility: Visibility,
    params: Vec<(Mode, Box<str>)>,
    returns: Option<Box<str>>,
    copies: usize,
    freezes: usize,
    leaks: usize,
    tries: usize,
    file: Box<str>,
    line: u32,
}

#[derive(Debug)]
struct StructFacts {
    /// `module::name` as shown.
    item: String,
    visibility: Visibility,
    open: bool,
    copy: bool,
    /// Name, type as written (`#` in front when frozen) and whether it is `@mut`.
    fields: Vec<(Box<str>, Box<str>, bool)>,
    file: Box<str>,
    line: u32,
}

#[derive(Debug)]
struct RawFacts {
    /// The text with every run of white space made one space, so that layout is no change.
    text: String,
    item: String,
    file: Box<str>,
    line: u32,
}

/// Compares two programs, each as its entry file and the files it imports. Both must pass
/// the check: otherwise the errors of the old program, or of the new one if the old is fine,
/// come back and nothing is compared.
pub(crate) fn diff(
    old: (Source<'_>, &[Source<'_>]),
    new: (Source<'_>, &[Source<'_>]),
) -> Result<Vec<Change>, Vec<Diagnostic>> {
    let old = facts_of(old.0, old.1, new.0.name)?;
    let new = facts_of(new.0, new.1, new.0.name)?;
    let mut changes = Vec::new();
    compare_procs(&old, &new, &mut changes);
    compare_structs(&old, &new, &mut changes);
    compare_raws(&old, &new, &mut changes);
    changes.sort_by(|left, right| {
        (&left.file, left.line, left.kind, &left.item, &left.detail).cmp(&(
            &right.file,
            right.line,
            right.kind,
            &right.item,
            &right.detail,
        ))
    });
    Ok(changes)
}

/// The facts of a program. Its entry file is the same module in both programs whatever the
/// file is called, so its items are keyed without a module and shown as in `label`.
fn facts_of(
    entry: Source<'_>,
    imports: &[Source<'_>],
    label: &str,
) -> Result<Facts, Vec<Diagnostic>> {
    let loaded = super::load_sources(entry, imports)
        .map_err(|error| super::diagnostics_of(&error, &super::file_name(entry.name)))?;
    let analysis = super::analyze(&loaded)?;
    let names = Names {
        entry: entry.name,
        label,
    };
    Ok(collect(&loaded, &analysis, &names))
}

/// How the modules of one program are named.
struct Names<'a> {
    entry: &'a str,
    label: &'a str,
}

impl Names<'_> {
    /// The module as items are matched: the entry file has no name.
    fn key(&self, module: &str) -> String {
        if module == self.entry {
            String::new()
        } else {
            module.to_owned()
        }
    }

    /// The module as it is shown.
    fn shown(&self, module: &str) -> String {
        if module == self.entry {
            self.label.to_owned()
        } else {
            module.to_owned()
        }
    }
}

fn collect(loaded: &[Loaded], analysis: &Analysis, names: &Names<'_>) -> Facts {
    let mut facts = Facts::default();
    let declarations = &analysis.declarations;
    for module in &analysis.modules {
        let written = loaded.iter().find(|file| file.name == module.name);
        let file = format!("{}.gruv", module.name);
        for proc in module.procs.iter().filter(|proc| proc.args.is_empty()) {
            let signature = super::proc_signature(proc, &module.name, declarations);
            let source = written.and_then(|file| {
                file.module
                    .procs
                    .iter()
                    .find(|written| written.name == proc.name)
            });
            let (kind, counts) = source.map_or((Kind::Proc, Counts::default()), |source| {
                (source.kind, count_body(&source.body))
            });
            facts.procs.insert(
                format!("{}::{}", names.key(&module.name), proc.name),
                ProcFacts {
                    item: format!("{}::{}", names.shown(&module.name), proc.name),
                    kind,
                    visibility: signature.visibility,
                    params: signature
                        .params
                        .iter()
                        .map(|param| (param.mode, param.ty.clone()))
                        .collect(),
                    returns: signature.returns,
                    copies: counts.copies,
                    freezes: counts.freezes,
                    leaks: counts.leaks,
                    tries: counts.tries,
                    file: signature.file,
                    line: signature.lines.first,
                },
            );
        }
        for (index, raw) in written
            .iter()
            .flat_map(|file| file.module.raws.iter())
            .enumerate()
        {
            facts.raws.push(RawFacts {
                text: raw.text.split_whitespace().collect::<Vec<_>>().join(" "),
                item: format!("{}::raw#{}", names.shown(&module.name), index + 1),
                file: file.as_str().into(),
                line: raw.position.line,
            });
        }
    }
    for item in declarations.written_structs() {
        let signature = super::struct_signature(&item, declarations);
        facts.structs.insert(
            format!("{}::{}", names.key(&item.module), item.name),
            StructFacts {
                item: format!("{}::{}", names.shown(&item.module), item.name),
                visibility: signature.visibility,
                open: signature.open,
                copy: signature.copy,
                fields: signature
                    .fields
                    .iter()
                    .map(|field| (field.name.clone(), field.ty.clone(), field.mutable))
                    .collect(),
                file: signature.file,
                line: signature.lines.first,
            },
        );
    }
    facts
}

/// How many times a body calls `.copy()`, freezes with `#`, gives up a duty to free with
/// `.leak()` and writes a `?`, which is a way out of the proc that is not a `return`.
#[derive(Debug, Default)]
struct Counts {
    copies: usize,
    freezes: usize,
    leaks: usize,
    tries: usize,
}

fn count_body(body: &ast::ProcBody) -> Counts {
    let mut counts = Counts::default();
    if let ast::ProcBody::Gruv(stmts) = body {
        count_stmts(stmts, &mut counts);
    }
    counts
}

fn count_stmts(stmts: &[Stmt], counts: &mut Counts) {
    for stmt in stmts {
        count_stmt(stmt, counts);
    }
}

// The wildcards below let a new kind of statement or expression compile, but not be counted:
// a new form that holds other expressions has to be added to these two functions.
fn count_stmt(stmt: &Stmt, counts: &mut Counts) {
    match &stmt.kind {
        StmtKind::Let { value, .. }
        | StmtKind::Expr(value)
        | StmtKind::Return(Some(value))
        | StmtKind::Out(value) => {
            count_expr(value, counts);
        }
        StmtKind::Assign { target, value, .. } => {
            count_expr(target, counts);
            count_expr(value, counts);
        }
        StmtKind::If {
            condition,
            then,
            otherwise,
        } => {
            count_expr(condition, counts);
            count_stmts(then, counts);
            count_stmts(otherwise, counts);
        }
        StmtKind::While {
            condition,
            step,
            body,
        } => {
            count_expr(condition, counts);
            if let Some(step) = step {
                count_stmt(step, counts);
            }
            count_stmts(body, counts);
        }
        StmtKind::IfIs {
            value,
            then,
            otherwise,
            ..
        } => {
            count_expr(value, counts);
            count_stmts(then, counts);
            count_stmts(otherwise, counts);
        }
        StmtKind::Match { value, arms } => {
            count_expr(value, counts);
            arms.iter().for_each(|arm| count_stmts(&arm.body, counts));
        }
        StmtKind::Defer { body, .. } => count_stmts(body, counts),
        _ => {}
    }
}

fn count_expr(expr: &Expr, counts: &mut Counts) {
    match &expr.kind {
        ExprKind::Method {
            receiver,
            name,
            args,
        } => {
            match &**name {
                "copy" => counts.copies += 1,
                "leak" => counts.leaks += 1,
                _ => {}
            }
            count_expr(receiver, counts);
            args.iter().for_each(|arg| count_expr(arg, counts));
        }
        ExprKind::Freeze(inner) => {
            counts.freezes += 1;
            count_expr(inner, counts);
        }
        ExprKind::Try(node) => {
            counts.tries += 1;
            count_expr(&node.value, counts);
            if let Some(handler) = &node.handler {
                count_stmts(&handler.body, counts);
            }
        }
        ExprKind::Field(inner, _)
        | ExprKind::Borrow { inner, .. }
        | ExprKind::Move { inner, .. }
        | ExprKind::Unary(_, inner) => count_expr(inner, counts),
        ExprKind::Call(_, args) => args.iter().for_each(|arg| count_expr(arg, counts)),
        ExprKind::Struct(literal) => literal
            .fields
            .iter()
            .for_each(|field| count_expr(&field.value, counts)),
        ExprKind::Binary(_, left, right) => {
            count_expr(left, counts);
            count_expr(right, counts);
        }
        ExprKind::Variant(literal) => literal
            .args
            .iter()
            .flat_map(|args| args.iter())
            .for_each(|arg| count_expr(arg, counts)),
        _ => {}
    }
}

const fn mark(mode: Mode) -> &'static str {
    match mode {
        Mode::Own => "@",
        Mode::OwnMut => "@mut",
        Mode::Ref => "&",
        Mode::RefMut => "&mut",
        Mode::Frozen => "#",
    }
}

const fn visibility(visibility: Visibility) -> &'static str {
    match visibility {
        Visibility::Private => "private",
        Visibility::Public => "pub",
    }
}

const fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Proc => "proc",
        Kind::Func => "func",
        Kind::Raw => "raw function",
    }
}

fn proc_change(kind: ChangeKind, item: &str, facts: &ProcFacts, detail: String) -> Change {
    Change {
        kind,
        item: item.to_owned(),
        file: facts.file.clone(),
        line: facts.line,
        detail,
    }
}

/// A count that changed, as a change of the kind that says which way.
fn count_change(
    (added, removed): (ChangeKind, ChangeKind),
    what: &str,
    item: &str,
    facts: &ProcFacts,
    before: usize,
    after: usize,
) -> Option<Change> {
    let kind = match after.cmp(&before) {
        Ordering::Greater => added,
        Ordering::Less => removed,
        Ordering::Equal => return None,
    };
    Some(proc_change(
        kind,
        item,
        facts,
        format!("{what}: {before} -> {after}"),
    ))
}

fn compare_procs(old: &Facts, new: &Facts, changes: &mut Vec<Change>) {
    for (item, facts) in &new.procs {
        if let Some(before) = old.procs.get(item) {
            compare_proc(&facts.item, before, facts, changes);
        } else {
            changes.push(proc_change(
                ChangeKind::ItemAdded,
                &facts.item,
                facts,
                kind_name(facts.kind).to_owned(),
            ));
            note_counts(&facts.item, None, Some(facts), changes);
        }
    }
    for (item, facts) in &old.procs {
        if !new.procs.contains_key(item) {
            changes.push(proc_change(
                ChangeKind::ItemRemoved,
                &facts.item,
                facts,
                kind_name(facts.kind).to_owned(),
            ));
            note_counts(&facts.item, Some(facts), None, changes);
        }
    }
}

/// The raw and the counts of an item that exists on one side only.
fn note_counts(
    item: &str,
    old: Option<&ProcFacts>,
    new: Option<&ProcFacts>,
    changes: &mut Vec<Change>,
) {
    let Some(facts) = new.or(old) else { return };
    let is_raw = |side: Option<&ProcFacts>| side.is_some_and(|side| side.kind == Kind::Raw);
    changes.extend(raw_change(item, facts, (is_raw(old), is_raw(new))));
    let count = |side: Option<&ProcFacts>, of: fn(&ProcFacts) -> usize| side.map_or(0, of);
    changes.extend(count_change(
        (ChangeKind::CopyAdded, ChangeKind::CopyRemoved),
        "`.copy()` calls",
        item,
        facts,
        count(old, |side| side.copies),
        count(new, |side| side.copies),
    ));
    changes.extend(count_change(
        (ChangeKind::FreezeAdded, ChangeKind::FreezeRemoved),
        "`#` freezes",
        item,
        facts,
        count(old, |side| side.freezes),
        count(new, |side| side.freezes),
    ));
    changes.extend(count_change(
        (ChangeKind::LeakAdded, ChangeKind::LeakRemoved),
        "`.leak()` calls",
        item,
        facts,
        count(old, |side| side.leaks),
        count(new, |side| side.leaks),
    ));
    changes.extend(count_change(
        (ChangeKind::TryAdded, ChangeKind::TryRemoved),
        "`?` operators",
        item,
        facts,
        count(old, |side| side.tries),
        count(new, |side| side.tries),
    ));
}

fn raw_change(item: &str, facts: &ProcFacts, raw: (bool, bool)) -> Option<Change> {
    let (kind, detail) = match raw {
        (false, true) => (ChangeKind::RawAdded, "a raw function: its C is not checked"),
        (true, false) => (ChangeKind::RawRemoved, "no longer a raw function"),
        _ => return None,
    };
    Some(proc_change(kind, item, facts, detail.to_owned()))
}

fn compare_proc(item: &str, old: &ProcFacts, new: &ProcFacts, changes: &mut Vec<Change>) {
    note_counts(item, Some(old), Some(new), changes);
    let here = |kind, detail: String| proc_change(kind, item, new, detail);
    match (old.kind, new.kind) {
        (Kind::Func, Kind::Proc) => {
            changes.push(here(ChangeKind::FuncBecameProc, "func -> proc".to_owned()));
        }
        (Kind::Proc, Kind::Func) => {
            changes.push(here(ChangeKind::ProcBecameFunc, "proc -> func".to_owned()));
        }
        _ => {}
    }
    if old.visibility != new.visibility {
        changes.push(here(
            ChangeKind::VisibilityChanged,
            format!(
                "{} -> {}",
                visibility(old.visibility),
                visibility(new.visibility)
            ),
        ));
    }
    if old.returns != new.returns {
        let show = |ty: &Option<Box<str>>| ty.as_deref().unwrap_or("nothing").to_owned();
        changes.push(here(
            ChangeKind::SignatureChanged,
            format!("returns {} -> {}", show(&old.returns), show(&new.returns)),
        ));
    }
    if old.params.len() != new.params.len() {
        changes.push(here(
            ChangeKind::SignatureChanged,
            format!("parameters: {} -> {}", old.params.len(), new.params.len()),
        ));
        return;
    }
    for (index, (before, after)) in old.params.iter().zip(&new.params).enumerate() {
        let (kind, detail) = match (before.0, after.0) {
            (from, to) if from == to && before.1 == after.1 => continue,
            (from, to) if from == to => (
                ChangeKind::SignatureChanged,
                format!("parameter {}: type {} -> {}", index + 1, before.1, after.1),
            ),
            (from, to) => {
                let kind = match (from == Mode::Frozen, to == Mode::Frozen) {
                    (false, true) => ChangeKind::FreezeAdded,
                    (true, false) => ChangeKind::FreezeRemoved,
                    _ => ChangeKind::ParamChanged,
                };
                let detail = format!(
                    "parameter {}: `{}` {} -> `{}` {}",
                    index + 1,
                    mark(from),
                    before.1,
                    mark(to),
                    after.1
                );
                (kind, detail)
            }
        };
        changes.push(here(kind, detail));
    }
}

fn struct_change(kind: ChangeKind, item: &str, facts: &StructFacts, detail: String) -> Change {
    Change {
        kind,
        item: item.to_owned(),
        file: facts.file.clone(),
        line: facts.line,
        detail,
    }
}

fn compare_structs(old: &Facts, new: &Facts, changes: &mut Vec<Change>) {
    for (item, facts) in &new.structs {
        if let Some(before) = old.structs.get(item) {
            compare_struct(&facts.item, before, facts, changes);
        } else {
            struct_alone(facts, true, changes);
        }
    }
    for (item, facts) in &old.structs {
        if !new.structs.contains_key(item) {
            struct_alone(facts, false, changes);
        }
    }
}

/// A struct that only one side has: the item, and what it brings with it.
fn struct_alone(facts: &StructFacts, added: bool, changes: &mut Vec<Change>) {
    let [item, copy, freeze] = if added {
        [
            ChangeKind::ItemAdded,
            ChangeKind::CopyAdded,
            ChangeKind::FreezeAdded,
        ]
    } else {
        [
            ChangeKind::ItemRemoved,
            ChangeKind::CopyRemoved,
            ChangeKind::FreezeRemoved,
        ]
    };
    let here = |kind, detail: String| struct_change(kind, &facts.item, facts, detail);
    changes.push(here(item, "struct".to_owned()));
    if facts.copy {
        changes.push(here(copy, "has Copy".to_owned()));
    }
    let frozen = facts.fields.iter().filter(|(_, ty, _)| ty.starts_with('#'));
    changes.extend(frozen.map(|(name, ty, _)| here(freeze, format!("field `{name}`: {ty}"))));
}

fn compare_struct(item: &str, old: &StructFacts, new: &StructFacts, changes: &mut Vec<Change>) {
    let here = |kind, detail: String| struct_change(kind, item, new, detail);
    match (old.copy, new.copy) {
        (false, true) => changes.push(here(ChangeKind::CopyAdded, "has Copy added".to_owned())),
        (true, false) => changes.push(here(ChangeKind::CopyRemoved, "has Copy removed".to_owned())),
        _ => {}
    }
    if old.visibility != new.visibility {
        changes.push(here(
            ChangeKind::VisibilityChanged,
            format!(
                "{} -> {}",
                visibility(old.visibility),
                visibility(new.visibility)
            ),
        ));
    }
    if old.open != new.open {
        let show = |open| if open { "open" } else { "closed" };
        changes.push(here(
            ChangeKind::VisibilityChanged,
            format!("fields {} -> {}", show(old.open), show(new.open)),
        ));
    }
    for (name, ty, mutable) in &new.fields {
        let Some((_, before, was_mutable)) = old.fields.iter().find(|(old, ..)| old == name) else {
            changes.push(here(
                ChangeKind::SignatureChanged,
                format!("field `{name}` added: {ty}"),
            ));
            if ty.starts_with('#') {
                changes.push(here(
                    ChangeKind::FreezeAdded,
                    format!("field `{name}`: {ty}"),
                ));
            }
            continue;
        };
        match (before.starts_with('#'), ty.starts_with('#')) {
            (false, true) => {
                changes.push(here(
                    ChangeKind::FreezeAdded,
                    format!("field `{name}`: {before} -> {ty}"),
                ));
            }
            (true, false) => {
                changes.push(here(
                    ChangeKind::FreezeRemoved,
                    format!("field `{name}`: {before} -> {ty}"),
                ));
            }
            _ if before != ty => changes.push(here(
                ChangeKind::SignatureChanged,
                format!("field `{name}`: {before} -> {ty}"),
            )),
            _ => {}
        }
        if was_mutable != mutable {
            changes.push(here(
                ChangeKind::SignatureChanged,
                format!("field `{name}`: `@mut` {was_mutable} -> {mutable}"),
            ));
        }
    }
    for (name, ty, _) in &old.fields {
        if !new.fields.iter().any(|(new, ..)| new == name) {
            changes.push(here(
                ChangeKind::SignatureChanged,
                format!("field `{name}` removed: {ty}"),
            ));
            if ty.starts_with('#') {
                changes.push(here(
                    ChangeKind::FreezeRemoved,
                    format!("field `{name}`: {ty}"),
                ));
            }
        }
    }
}

/// The `raw { }` blocks that only one side has. Blocks are matched by their text, so adding
/// one in front of another does not make the other new.
fn compare_raws(old: &Facts, new: &Facts, changes: &mut Vec<Change>) {
    let unmatched = |ours: &[RawFacts], theirs: &[RawFacts]| {
        let mut left: Vec<&str> = theirs.iter().map(|raw| raw.text.as_str()).collect();
        ours.iter()
            .filter(|raw| match left.iter().position(|text| *text == raw.text) {
                Some(found) => {
                    left.swap_remove(found);
                    false
                }
                None => true,
            })
            .map(|raw| Change {
                kind: ChangeKind::RawAdded,
                item: raw.item.clone(),
                file: raw.file.clone(),
                line: raw.line,
                detail: "an unnamed `raw { }` block, named by its place in the file".to_owned(),
            })
            .collect::<Vec<_>>()
    };
    changes.extend(unmatched(&new.raws, &old.raws));
    changes.extend(
        unmatched(&old.raws, &new.raws)
            .into_iter()
            .map(|change| Change {
                kind: ChangeKind::RawRemoved,
                ..change
            }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(old: &str, new: &str) -> Vec<(&'static str, String)> {
        let source = |text| Source { name: "main", text };
        let changes = diff((source(old), &[]), (source(new), &[])).unwrap_or_else(|errors| {
            panic!("a program does not check: {errors:?}");
        });
        changes
            .into_iter()
            .map(|change| (change.kind.as_str(), change.item))
            .collect()
    }

    fn kinds(old: &str, new: &str) -> Vec<&'static str> {
        run(old, new).into_iter().map(|(kind, _)| kind).collect()
    }

    const MAIN: &str = "proc main() @i32 { return 0; }\n";

    fn with(extra: &str) -> String {
        format!("{extra}\n{MAIN}")
    }

    /// A pair of programs and the changes from the first to the second.
    struct Case(
        &'static str,
        &'static str,
        &'static str,
        &'static [(&'static str, &'static str)],
    );

    const CASES: &[Case] = &[
        Case(
            "raw function added",
            "",
            "raw show(n: @i32) { printf(\"%d\", n); }",
            &[("item_added", "main::show"), ("raw_added", "main::show")],
        ),
        Case(
            "raw function removed",
            "raw show(n: @i32) { printf(\"%d\", n); }",
            "",
            &[
                ("item_removed", "main::show"),
                ("raw_removed", "main::show"),
            ],
        ),
        Case(
            "raw block added",
            "",
            "raw {\n    #include <stdio.h>\n}",
            &[("raw_added", "main::raw#1")],
        ),
        Case(
            "raw block removed",
            "raw {\n    #include <stdio.h>\n}",
            "",
            &[("raw_removed", "main::raw#1")],
        ),
        Case(
            "a proc became a raw function",
            "proc f(n: @i32) { }",
            "raw f(n: @i32) { }",
            &[("raw_added", "main::f")],
        ),
        Case(
            "copy added to a proc",
            "proc f(n: @i32) @i32 { return @n; }",
            "proc f(n: @i32) @i32 { return n.copy(); }",
            &[("copy_added", "main::f")],
        ),
        Case(
            "copy removed from a proc",
            "proc f(n: @i32) @i32 { return n.copy(); }",
            "proc f(n: @i32) @i32 { return @n; }",
            &[("copy_removed", "main::f")],
        ),
        Case(
            "copy added inside a match arm",
            "enum E { A(@i32), B }\nproc f(e: &E, n: @i32) @i32 {\n    match e { E::A(x) => { return @n; }, E::B => { return @n; }, }\n}",
            "enum E { A(@i32), B }\nproc f(e: &E, n: @i32) @i32 {\n    match e { E::A(x) => { return n.copy(); }, E::B => { return @n; }, }\n}",
            &[("copy_added", "main::f")],
        ),
        Case(
            "copy added in a variant's data",
            "enum E { A(@i32) }\nproc f(n: @i32) @E { return E::A(@n); }",
            "enum E { A(@i32) }\nproc f(n: @i32) @E { return E::A(n.copy()); }",
            &[("copy_added", "main::f")],
        ),
        Case(
            "has Copy added",
            "struct P { x: @i32 }",
            "struct P { x: @i32 }\nP has Copy;",
            &[("copy_added", "main::P")],
        ),
        Case(
            "has Copy removed",
            "struct P { x: @i32 }\nP has Copy;",
            "struct P { x: @i32 }",
            &[("copy_removed", "main::P")],
        ),
        Case(
            "func became proc",
            "func f(n: @i32) @i32 { return n + 1; }",
            "proc f(n: @i32) @i32 { return n + 1; }",
            &[("func_became_proc", "main::f")],
        ),
        Case(
            "proc became func",
            "proc f(n: @i32) @i32 { return n + 1; }",
            "func f(n: @i32) @i32 { return n + 1; }",
            &[("proc_became_func", "main::f")],
        ),
        Case(
            "freeze added in a body",
            "struct P { x: @i32 }\nproc f() { let p = P { x: 1 }; }",
            "struct P { x: @i32 }\nproc f() { let p = P { x: 1 }; let q = #p; }",
            &[("freeze_added", "main::f")],
        ),
        Case(
            "freeze removed in a body",
            "struct P { x: @i32 }\nproc f() { let p = P { x: 1 }; let q = #p; }",
            "struct P { x: @i32 }\nproc f() { let p = P { x: 1 }; }",
            &[("freeze_removed", "main::f")],
        ),
        Case(
            "leak added in a body",
            "struct P { x: @i32 }\nproc f() { let p = P { x: 1 }; }",
            "struct P { x: @i32 }\nproc f() { let p = P { x: 1 }; @p.leak(); }",
            &[("leak_added", "main::f")],
        ),
        Case(
            "leak removed in a body",
            "struct P { x: @i32 }\nproc f() { let p = P { x: 1 }; @p.leak(); }",
            "struct P { x: @i32 }\nproc f() { let p = P { x: 1 }; @p.free(); }",
            &[("leak_removed", "main::f")],
        ),
        Case(
            "a leak in a deferred action counts",
            "struct P { x: @i32 }\nproc f() { let p = P { x: 1 }; defer @p.free(); }",
            "struct P { x: @i32 }\nproc f() { let p = P { x: 1 }; defer @p.leak(); }",
            &[("leak_added", "main::f")],
        ),
        Case(
            "a parameter gained #",
            "struct P { x: @i32 }\nproc f(p: @P) { }",
            "struct P { x: @i32 }\nproc f(p: #P) { }",
            &[("freeze_added", "main::f")],
        ),
        Case(
            "a parameter lost #",
            "struct P { x: @i32 }\nproc f(p: #P) { }",
            "struct P { x: @i32 }\nproc f(p: @P) { }",
            &[("freeze_removed", "main::f")],
        ),
        Case(
            "a field gained #",
            "struct P { x: @i32 }\nstruct Q { p: @P }",
            "struct P { x: @i32 }\nstruct Q { p: #P }",
            &[("freeze_added", "main::Q")],
        ),
        Case(
            "a field lost #",
            "struct P { x: @i32 }\nstruct Q { p: #P }",
            "struct P { x: @i32 }\nstruct Q { p: @P }",
            &[("freeze_removed", "main::Q")],
        ),
        Case(
            "a borrow became a mutable borrow",
            "struct P { x: @mut i32 }\nproc f(p: &P) { }",
            "struct P { x: @mut i32 }\nproc f(p: &mut P) { }",
            &[("param_changed", "main::f")],
        ),
        Case(
            "a borrow became a move",
            "struct P { x: @i32 }\nproc f(p: &P) { }",
            "struct P { x: @i32 }\nproc f(p: @P) { }",
            &[("param_changed", "main::f")],
        ),
        Case(
            "the return type changed",
            "proc f() @i32 { return 1; }",
            "proc f() @i64 { return 1; }",
            &[("signature_changed", "main::f")],
        ),
        Case(
            "a parameter was added",
            "proc f() { }",
            "proc f(n: @i32) { }",
            &[("signature_changed", "main::f")],
        ),
        Case(
            "a field type changed",
            "struct P { x: @i32 }",
            "struct P { x: @i64 }",
            &[("signature_changed", "main::P")],
        ),
        Case(
            "a proc was added",
            "",
            "proc g() { }",
            &[("item_added", "main::g")],
        ),
        Case(
            "a func was removed",
            "func g() { }",
            "",
            &[("item_removed", "main::g")],
        ),
        Case(
            "a struct was added",
            "",
            "struct P { x: @i32 }",
            &[("item_added", "main::P")],
        ),
        Case(
            "a struct was removed",
            "struct P { x: @i32 }",
            "",
            &[("item_removed", "main::P")],
        ),
        Case(
            "a proc became pub",
            "proc g() { }",
            "pub proc g() { }",
            &[("visibility_changed", "main::g")],
        ),
        Case(
            "a struct became open",
            "pub struct P { x: @i32 }",
            "pub open struct P { x: @i32 }",
            &[("visibility_changed", "main::P")],
        ),
    ];

    #[test]
    fn each_kind_of_change_is_reported_with_its_item() {
        for Case(name, old, new, expected) in CASES {
            let found = run(&with(old), &with(new));
            let wanted: Vec<_> = expected
                .iter()
                .map(|(kind, item)| (*kind, (*item).to_owned()))
                .collect();
            assert_eq!(found, wanted, "{name}");
            // the other way round, each change is its opposite
            let mut back: Vec<_> = run(&with(new), &with(old))
                .into_iter()
                .map(|(kind, item)| (opposite(kind), item))
                .collect();
            let mut forth = found;
            forth.sort();
            back.sort();
            assert_eq!(forth, back, "{name}, reversed");
        }
    }

    /// The kind that says the same of the change undone.
    fn opposite(kind: &str) -> &str {
        const PAIRS: [(&str, &str); 7] = [
            ("raw_added", "raw_removed"),
            ("copy_added", "copy_removed"),
            ("freeze_added", "freeze_removed"),
            ("leak_added", "leak_removed"),
            ("func_became_proc", "proc_became_func"),
            ("item_added", "item_removed"),
            ("param_changed", "param_changed"),
        ];
        PAIRS
            .iter()
            .find_map(|&(first, second)| match kind {
                _ if kind == first => Some(second),
                _ if kind == second => Some(first),
                _ => None,
            })
            .unwrap_or(kind)
    }

    #[test]
    fn changes_say_where_and_what_in_a_stable_order() {
        let old = "proc a() @i32 { return 1; }\nproc b() @i32 { return 1; }\nproc main() { }\n";
        let new = "proc a() @i64 { return 1; }\nproc b() @i64 { return 1; }\nproc main() { }\n\nproc c() { }\n";
        let source = |text| Source { name: "main", text };
        let changes = diff((source(old), &[]), (source(new), &[])).unwrap();
        let shown: Vec<_> = changes.iter().map(ToString::to_string).collect();
        assert_eq!(
            shown,
            [
                "main.gruv:1: signature_changed main::a: returns i32 -> i64",
                "main.gruv:2: signature_changed main::b: returns i32 -> i64",
                "main.gruv:5: item_added main::c: proc",
            ]
        );
        let again = diff((source(old), &[]), (source(new), &[])).unwrap();
        assert_eq!(changes, again);
    }

    #[test]
    fn a_count_that_changes_says_the_new_count() {
        let old = "proc f(a: @i32, b: @i32) @i32 { return a.copy(); }";
        let new = "proc f(a: @i32, b: @i32) @i32 { return a.copy() + b.copy() + a.copy(); }";
        let source = |text| Source { name: "main", text };
        let changes = diff((source(&with(old)), &[]), (source(&with(new)), &[])).unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].detail, "`.copy()` calls: 1 -> 3");
    }

    #[test]
    fn layout_and_comments_are_no_change() {
        let old =
            "proc f(n: @i32) @i32 {\n    return n + 1;\n}\nraw {\n    #include <stdio.h>\n}\n";
        let new = "// what f does\nproc f(n: @i32) @i32 {\n\n  // add one\n  return n + 1;\n}\n\nraw { #include <stdio.h> }\n";
        assert_eq!(kinds(&with(old), &with(new)), Vec::<&str>::new());
    }

    #[test]
    fn a_raw_block_is_matched_by_its_text_not_its_place() {
        let one = "raw {\n    #include <stdio.h>\n}\n";
        let two = "raw {\n    #include <stdlib.h>\n}\nraw {\n    #include <stdio.h>\n}\n";
        let found = run(&with(one), &with(two));
        assert_eq!(found, [("raw_added", "main::raw#1".to_owned())]);
    }

    #[test]
    fn a_program_with_errors_gets_its_diagnostics_and_no_diff() {
        let source = |text| Source { name: "main", text };
        let broken = "proc main() { let x: @i32 = true; }";
        let errors = diff((source(broken), &[]), (source(MAIN), &[])).unwrap_err();
        assert_eq!(errors[0].code.as_str(), "E0312");
        let errors = diff((source(MAIN), &[]), (source(broken), &[])).unwrap_err();
        assert_eq!(errors[0].code.as_str(), "E0312");
    }

    #[test]
    fn items_of_imported_files_are_matched_by_module_and_name() {
        let main = "import util;\nproc main() @i32 { return util::one(); }\n";
        let source = |text| Source { name: "main", text };
        let file = |text| Source { name: "util", text };
        let old = file("pub proc one() @i32 { return 1; }");
        let new = file("pub proc one() @i32 { return 1; }\npub raw two() { }");
        let changes = diff((source(main), &[old]), (source(main), &[new])).unwrap();
        let found: Vec<_> = changes
            .iter()
            .map(|change| (change.kind.as_str(), change.item.as_str(), &*change.file))
            .collect();
        assert_eq!(
            found,
            [
                ("item_added", "util::two", "util.gruv"),
                ("raw_added", "util::two", "util.gruv"),
            ]
        );
    }

    #[test]
    fn a_new_item_counts_its_copies_and_freezes_from_nothing() {
        let found = kinds(
            &with(""),
            &with("proc g(n: @i32) @i32 { return n.copy(); }"),
        );
        assert_eq!(found, ["item_added", "copy_added"]);
    }

    const HALF: &str = "proc half(n: @i32) @Result<@i32, @i32> { return Result::Ok(n / 2); }\n";

    #[test]
    fn a_question_mark_in_a_body_is_a_new_way_out() {
        let plain = format!("{HALF}proc run() @Result<@i32, @i32> {{ return half(4); }}");
        let tried = format!(
            "{HALF}proc run() @Result<@i32, @i32> {{ let n = half(4)?; return Result::Ok(n.copy()); }}"
        );
        let found = kinds(&with(&plain), &with(&tried));
        assert_eq!(found, ["copy_added", "try_added"]);
        let back = kinds(&with(&tried), &with(&plain));
        assert_eq!(back, ["copy_removed", "try_removed"]);
    }

    #[test]
    fn a_handler_block_counts_the_question_marks_inside_it_too() {
        let source = format!(
            "{HALF}proc run() @i32 {{ let n = half(4)? {{ let m = half(2)? {{ out 1; }}; out m.copy(); }}; return n.copy(); }}"
        );
        let report = run(
            &with(&format!("{HALF}proc run() @i32 {{ return 1; }}")),
            &with(&source),
        );
        assert_eq!(
            report,
            [
                ("copy_added", "main::run".to_owned()),
                ("try_added", "main::run".to_owned())
            ],
            "the `?` in the handler counts as well as the one outside it"
        );
    }
}
