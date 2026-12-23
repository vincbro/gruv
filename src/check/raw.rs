//! What a `raw` block's C text goes through before it is written out.

use std::{iter::Peekable, str::CharIndices};

use super::Result;

/// Takes the `#include` lines out of `text`, in order.
pub(super) fn split_includes(text: &str) -> (String, Vec<Box<str>>) {
    let mut body = String::with_capacity(text.len());
    let mut includes = Vec::new();
    for line in text.split_inclusive('\n') {
        if line.trim_start().starts_with("#include") {
            includes.push(line.trim().into());
        } else {
            body.push_str(line);
        }
    }
    (body, includes)
}

type Chars<'a> = Peekable<CharIndices<'a>>;

/// Replaces each name in `text` for which `replace` gives a new one. A name after `.` or `->`
/// is a field, and a name in a string, a character, a comment or a `#` line is not a name,
/// so none of those are asked about.
pub(super) fn rewrite(
    text: &str,
    mut replace: impl FnMut(&str) -> Result<Option<Box<str>>>,
) -> Result<String> {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.char_indices().peekable();
    let mut line_start = true;
    while let Some((start, c)) = chars.next() {
        match c {
            '#' if line_start => copy_line(&mut chars, &mut out, c),
            '"' | '\'' => copy_quoted(&mut chars, &mut out, c),
            '/' if next_is(&mut chars, '/') => copy_line(&mut chars, &mut out, c),
            '/' if next_is(&mut chars, '*') => copy_block_comment(&mut chars, &mut out),
            _ if is_word_char(c) => {
                let end = word_end(&mut chars, start + c.len_utf8());
                let word = &text[start..end];
                let renamed = if c.is_ascii_digit() || is_member(&out) {
                    None
                } else {
                    replace(word)?
                };
                out.push_str(renamed.as_deref().unwrap_or(word));
            }
            _ => out.push(c),
        }
        line_start = c == '\n' || (line_start && c.is_whitespace());
    }
    Ok(out)
}

fn is_word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn next_is(chars: &mut Chars<'_>, wanted: char) -> bool {
    matches!(chars.peek(), Some((_, next)) if *next == wanted)
}

/// Reads on to the end of the word that starts before `end`, and gives the end.
fn word_end(chars: &mut Chars<'_>, mut end: usize) -> usize {
    while let Some((index, next)) = chars.next_if(|(_, next)| is_word_char(*next)) {
        end = index + next.len_utf8();
    }
    end
}

/// Whether the text before a word makes it a field: it follows `.` or `->`.
fn is_member(before: &str) -> bool {
    let before = before.trim_end();
    before.ends_with("->") || before.ends_with('.')
}

/// Copies `first` and the rest of the line.
fn copy_line(chars: &mut Chars<'_>, out: &mut String, first: char) {
    out.push(first);
    while let Some((_, next)) = chars.next_if(|(_, next)| *next != '\n') {
        out.push(next);
    }
}

/// Copies what is left of a C string or character literal, up to its closing quote.
fn copy_quoted(chars: &mut Chars<'_>, out: &mut String, quote: char) {
    out.push(quote);
    while let Some((_, c)) = chars.next() {
        out.push(c);
        if c == '\\' {
            if let Some((_, escaped)) = chars.next() {
                out.push(escaped);
            }
        } else if c == quote {
            return;
        }
    }
}

/// Copies the `/` that starts a `/* .. */` comment and the rest of it.
fn copy_block_comment(chars: &mut Chars<'_>, out: &mut String) {
    out.push('/');
    let mut previous = ' ';
    for (_, c) in chars.by_ref() {
        out.push(c);
        if previous == '*' && c == '/' {
            return;
        }
        previous = c;
    }
}
