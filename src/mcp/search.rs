//! A plain search over the book, the primer and the meaning of every error code.
//!
//! No index and no stemming: the text is small, so each paragraph is scored on every call.

use std::{cmp, iter};

use super::book;
use crate::code::Code;

/// How many results a search returns at most.
const LIMIT: usize = 8;
/// How much of a paragraph a result shows.
const SNIPPET_CHARS: usize = 400;

/// One place that matches.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Hit {
    /// What to pass to `learn` or `explain` to read more: a topic name, `primer` or a code.
    pub(crate) source: String,
    pub(crate) snippet: String,
    pub(crate) score: usize,
}

/// The best matches for `query`, most relevant first. A paragraph scores for each word of the
/// query it contains, more if it contains all of them, and an error code that is named
/// scores most.
pub(crate) fn search(query: &str) -> Vec<Hit> {
    let words: Vec<String> = query
        .split_whitespace()
        .map(|word| {
            word.trim_matches(|ch: char| ",.?!;:".contains(ch))
                .to_lowercase()
        })
        .filter(|word| !word.is_empty())
        .collect();
    if words.is_empty() {
        return Vec::new();
    }
    let mut hits = Vec::new();
    let primer = ("primer".to_owned(), book::primer());
    let chapters = book::topics()
        .iter()
        .map(|topic| (topic.name.to_owned(), topic.text.as_str()));
    for (source, text) in iter::once(primer).chain(chapters) {
        hits.extend(paragraphs(text).filter_map(|paragraph| {
            let score = score(&words, paragraph)?;
            Some(Hit {
                source: source.clone(),
                snippet: snippet(paragraph),
                score,
            })
        }));
    }
    for code in Code::ALL {
        let text = format!("{}: {}", code.as_str(), code.meaning());
        let named = words
            .iter()
            .any(|word| word.eq_ignore_ascii_case(code.as_str()));
        let found = score(&words, &text).map(|score| score + if named { 100 } else { 0 });
        hits.extend(found.map(|score| Hit {
            source: code.as_str().to_owned(),
            snippet: text,
            score,
        }));
    }
    hits.sort_by_key(|hit| cmp::Reverse(hit.score));
    hits.truncate(LIMIT);
    hits
}

/// The paragraphs of a text: what is between blank lines, with code blocks kept whole.
fn paragraphs(text: &str) -> impl Iterator<Item = &str> {
    let mut starts = Vec::new();
    let mut offset = 0;
    let mut in_code = false;
    let mut start = None;
    for line in text.split_inclusive('\n') {
        if line.starts_with("```") {
            in_code = !in_code;
        }
        let blank = line.trim().is_empty() && !in_code;
        match (blank, start) {
            (false, None) => start = Some(offset),
            (true, Some(from)) => {
                starts.push((from, offset));
                start = None;
            }
            _ => {}
        }
        offset += line.len();
    }
    if let Some(from) = start {
        starts.push((from, offset));
    }
    starts
        .into_iter()
        .filter_map(|(from, to)| text.get(from..to))
        .map(str::trim)
}

/// Zero matches is no result. Words found count once and each repeat adds a little.
fn score(words: &[String], paragraph: &str) -> Option<usize> {
    let lower = paragraph.to_lowercase();
    let mut found = 0;
    let mut total = 0;
    for word in words {
        let count = lower.matches(word.as_str()).count();
        if count > 0 {
            found += 1;
            total += 10 + count.min(5);
        }
    }
    if found == 0 {
        return None;
    }
    Some(total + if found == words.len() { 20 } else { 0 })
}

fn snippet(paragraph: &str) -> String {
    let mut shown: String = paragraph.chars().take(SNIPPET_CHARS).collect();
    if shown.len() < paragraph.len() {
        shown.push('…');
    }
    shown
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_that_is_named_comes_first() {
        let hits = search("E0344");
        assert_eq!(hits.first().map(|hit| hit.source.as_str()), Some("E0344"));
    }

    #[test]
    fn a_question_finds_the_chapter_that_answers_it() {
        let hits = search("moved in a loop");
        assert!(
            hits.iter().any(|hit| hit.source == "moves"),
            "{:?}",
            hits.iter().map(|hit| &hit.source).collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_symbol_is_a_word() {
        assert_ne!(search("&mut"), []);
    }

    #[test]
    fn nothing_matches_nonsense_and_there_are_at_most_a_few_results() {
        assert_eq!(search("zzzqqq"), []);
        assert_eq!(search("   "), []);
        assert!(search("the").len() <= LIMIT);
    }

    #[test]
    fn paragraphs_keep_code_blocks_whole() {
        let text = "one\ntwo\n\n```\na\n\nb\n```\n\nlast";
        let found: Vec<_> = paragraphs(text).collect();
        assert_eq!(found, ["one\ntwo", "```\na\n\nb\n```", "last"]);
    }
}
