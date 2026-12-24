//! The book and the primer, built into the binary and cut into topics.
//!
//! What `learn` teaches is what the compiler does today, which is what `book.md` describes
//! and what the tests compile, so the text is embedded and no file is read at run time.

use std::sync::OnceLock;

const BOOK: &str = include_str!("../../book.md");
const PRIMER: &str = include_str!("primer.md");

/// The topic name of each chapter of the book, in order, and of the last section, the flags.
/// A test fails when the book gets a chapter that has no name here.
const NAMES: [&str; 18] = [
    "first-program",
    "numbers",
    "overflow",
    "control-flow",
    "procs",
    "structs",
    "writing",
    "borrows",
    "moves",
    "methods",
    "nested-structs",
    "enums",
    "generics",
    "modules",
    "raw",
    "errors",
    "not-yet",
    "flags",
];

/// One chapter of the book.
#[derive(Debug)]
pub(crate) struct Topic {
    pub(crate) name: &'static str,
    /// The heading of the chapter, without the `## `.
    pub(crate) title: String,
    /// The whole chapter, starting with its heading.
    pub(crate) text: String,
}

/// The short introduction for an agent that has never seen Gruv.
pub(crate) const fn primer() -> &'static str {
    PRIMER
}

/// Every topic, in the order of the book.
pub(crate) fn topics() -> &'static [Topic] {
    static TOPICS: OnceLock<Vec<Topic>> = OnceLock::new();
    TOPICS.get_or_init(|| split(BOOK))
}

/// The topic that `query` names: its name, its chapter number, or the start of its name if
/// that is unambiguous.
pub(crate) fn find(query: &str) -> Option<&'static Topic> {
    let query = query.trim().to_ascii_lowercase();
    let all = topics();
    if let Some(topic) = all.iter().find(|topic| topic.name == query) {
        return Some(topic);
    }
    if let Some(topic) = query
        .parse::<usize>()
        .ok()
        .and_then(|number| all.get(number.checked_sub(1)?))
    {
        return Some(topic);
    }
    let mut starting = all.iter().filter(|topic| topic.name.starts_with(&query));
    let first = starting.next()?;
    starting.next().is_none().then_some(first)
}

/// The chapters of `book`, which each start at a line that begins with `## `.
fn split(book: &str) -> Vec<Topic> {
    let mut chapters: Vec<(String, Vec<&str>)> = Vec::new();
    let mut in_code = false;
    for line in book.lines() {
        if line.starts_with("```") {
            in_code = !in_code;
        }
        match line.strip_prefix("## ") {
            Some(title) if !in_code => chapters.push((title.to_owned(), vec![line])),
            _ => {
                if let Some((_, lines)) = chapters.last_mut() {
                    lines.push(line);
                }
            }
        }
    }
    chapters
        .into_iter()
        .zip(NAMES)
        .map(|((title, lines), name)| Topic {
            name,
            title,
            text: lines
                .join("\n")
                .trim_end()
                .replace("cargo run -- ", "gruv "),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_chapter_of_the_book_is_a_topic() {
        let chapters = BOOK.lines().filter(|line| line.starts_with("## ")).count();
        assert_eq!(topics().len(), chapters, "a chapter has no name in NAMES");
        assert_eq!(chapters, NAMES.len());
    }

    #[test]
    fn topics_start_with_their_chapter() {
        let borrows = find("borrows").unwrap();
        assert!(borrows.title.contains("Lending"), "{}", borrows.title);
        assert!(borrows.text.starts_with("## 8. "));
        assert!(borrows.text.contains("&mut"));
    }

    #[test]
    fn a_topic_is_found_by_name_number_or_prefix() {
        assert_eq!(find("moves").unwrap().name, "moves");
        assert_eq!(find("9").unwrap().name, "moves");
        assert_eq!(find("Bor").unwrap().name, "borrows");
        assert!(find("m").is_none(), "`m` starts three names");
        assert!(find("0").is_none());
        assert!(find("19").is_none());
        assert!(find("nothing").is_none());
    }

    #[test]
    fn the_book_is_taught_for_the_installed_command() {
        assert!(
            !topics()
                .iter()
                .any(|topic| topic.text.contains("cargo run"))
        );
    }
}
