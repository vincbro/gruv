//! A program that is wrong and one that is right for each error code.
//!
//! The table is `examples.txt`, built into the binary. Its tests compile every entry: a wrong
//! program must give exactly its code and a right one must pass.

use std::sync::OnceLock;

use crate::{
    code::Code,
    query::{self, Diagnostic, Source},
};

const TABLE: &str = include_str!("examples.txt");

/// The name that an entry file has unless the table says otherwise.
const ENTRY_NAME: &str = "main";

/// A program: the entry file and the files it imports.
#[derive(Debug)]
pub(crate) struct Program {
    /// The module name of the entry file.
    pub(crate) name: String,
    pub(crate) entry: String,
    /// The other files as (module name, text).
    pub(crate) files: Vec<(String, String)>,
}

impl Program {
    fn new() -> Self {
        Self {
            name: ENTRY_NAME.to_owned(),
            entry: String::new(),
            files: Vec::new(),
        }
    }

    /// Every error of the program.
    pub(crate) fn check(&self) -> Vec<Diagnostic> {
        let imports: Vec<_> = self
            .files
            .iter()
            .map(|(name, text)| Source { name, text })
            .collect();
        let entry = Source {
            name: &self.name,
            text: &self.entry,
        };
        query::check_sources(entry, &imports)
    }

    /// The program as text for a person, with a line before each file that is not the entry.
    pub(crate) fn show(&self) -> String {
        let mut parts = Vec::new();
        if self.name != ENTRY_NAME {
            parts.push(format!("// file {}.gruv\n", self.name));
        }
        parts.push(format!("```gruv\n{}```\n", self.entry));
        for (name, text) in &self.files {
            parts.push(format!("\n// file {name}.gruv\n```gruv\n{text}```\n"));
        }
        parts.concat()
    }
}

/// What the table has for one code.
#[derive(Debug)]
pub(crate) struct Example {
    pub(crate) code: Code,
    pub(crate) wrong: Option<Program>,
    pub(crate) right: Option<Program>,
    /// Why there is no example, for a code that a program cannot trigger.
    pub(crate) none: Option<String>,
}

impl Example {
    const fn new(code: Code) -> Self {
        Self {
            code,
            wrong: None,
            right: None,
            none: None,
        }
    }
}

/// Which program of an entry a section adds to.
#[derive(Debug, Clone, Copy)]
enum Section {
    Wrong,
    Right,
    Reason,
}

/// The entry for `code`, if the table has one.
pub(crate) fn find(code: Code) -> Option<&'static Example> {
    table().iter().find(|example| example.code == code)
}

/// Every entry, in the order of the table.
pub(crate) fn table() -> &'static [Example] {
    static ENTRIES: OnceLock<Vec<Example>> = OnceLock::new();
    ENTRIES.get_or_init(|| parse(TABLE))
}

fn parse(table: &str) -> Vec<Example> {
    let mut entries: Vec<Example> = Vec::new();
    let mut section = None;
    for line in table.lines() {
        if line.starts_with('#') && section.is_none() && entries.is_empty() {
            continue;
        }
        if let Some(code) = line.strip_prefix("=== ") {
            section = None;
            entries.extend(query::find_code(code.trim()).map(Example::new));
        } else if let Some(header) = line.strip_prefix("--- ") {
            section = entries.last_mut().map(|entry| open(entry, header));
        } else if let (Some(entry), Some(section)) = (entries.last_mut(), &section) {
            append(entry, section, line);
        }
    }
    entries
}

/// Starts the section that `header` describes, and says where its lines go.
fn open(entry: &mut Example, header: &str) -> (Section, Option<String>) {
    let mut words = header.split_whitespace();
    let kind = match words.next() {
        Some("wrong") => Section::Wrong,
        Some("right") => Section::Right,
        _ => Section::Reason,
    };
    let (mut file, mut name) = (None, None);
    for word in words {
        match word.split_once('=') {
            Some(("file", value)) => file = Some(value.to_owned()),
            Some(("name", value)) => name = Some(value.to_owned()),
            _ => {}
        }
    }
    let program = match kind {
        Section::Wrong => Some(entry.wrong.get_or_insert_with(Program::new)),
        Section::Right => Some(entry.right.get_or_insert_with(Program::new)),
        Section::Reason => {
            entry.none = Some(String::new());
            None
        }
    };
    if let Some(program) = program {
        if let Some(name) = name {
            program.name = name;
        }
        if let Some(file) = &file {
            program.files.push((file.clone(), String::new()));
        }
    }
    (kind, file)
}

fn append(entry: &mut Example, section: &(Section, Option<String>), line: &str) {
    let (kind, file) = section;
    let program = match kind {
        Section::Wrong => entry.wrong.as_mut(),
        Section::Right => entry.right.as_mut(),
        Section::Reason => {
            if let Some(text) = &mut entry.none {
                text.push_str(line);
            }
            return;
        }
    };
    let Some(program) = program else { return };
    let text = match file {
        Some(_) => program.files.last_mut().map(|(_, text)| text),
        None => Some(&mut program.entry),
    };
    if let Some(text) = text {
        text.push_str(line);
        text.push('\n');
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn codes(diagnostics: &[Diagnostic]) -> Vec<&'static str> {
        diagnostics
            .iter()
            .map(|diagnostic| diagnostic.code.as_str())
            .collect()
    }

    #[test]
    fn every_code_has_exactly_one_entry_in_the_table() {
        for code in Code::ALL {
            let count = table().iter().filter(|entry| entry.code == *code).count();
            assert_eq!(count, 1, "{} has {count} entries", code.as_str());
        }
        assert_eq!(table().len(), Code::ALL.len());
    }

    #[test]
    fn a_code_has_two_programs_or_says_why_it_has_none() {
        for entry in table() {
            let code = entry.code.as_str();
            match (&entry.wrong, &entry.right, &entry.none) {
                (Some(_), Some(_), None) => {}
                (None, None, Some(reason)) => {
                    assert!(reason.len() > 20, "{code} gives a reason for having none");
                }
                _ => panic!("{code} has a wrong and a right program, or none and a reason"),
            }
        }
    }

    #[test]
    fn a_wrong_program_gives_its_code_and_no_other() {
        let mut failures = Vec::new();
        for entry in table() {
            let Some(wrong) = &entry.wrong else { continue };
            let found = wrong.check();
            let expected = vec![entry.code.as_str(); found.len()];
            if found.is_empty() || codes(&found) != expected {
                failures.push(format!("{} gave {:?}", entry.code.as_str(), codes(&found)));
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    #[test]
    fn a_right_program_passes_check() {
        let mut failures = Vec::new();
        for entry in table() {
            let Some(right) = &entry.right else { continue };
            let found = right.check();
            if let Some(first) = found.first() {
                failures.push(format!("{} gave {first}", entry.code.as_str()));
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    #[test]
    fn most_codes_have_an_example() {
        let with = table().iter().filter(|entry| entry.wrong.is_some()).count();
        assert!(with >= 75, "only {with} codes have an example");
    }
}
