//! Places in text: the compiler counts lines from 1 and columns from 1 in characters, and the
//! protocol counts both from 0, with columns in UTF-16 code units.

use crate::ast::Position;

/// A place the way the protocol says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Spot {
    pub(super) line: u32,
    pub(super) character: u32,
}

/// `(line, column)`, which is how places are ordered.
pub(super) const fn order(position: Position) -> (u32, u32) {
    (position.line, position.col)
}

fn line_number(line: u32) -> usize {
    usize::try_from(line).unwrap_or(usize::MAX)
}

/// The text of the line `line`, counted from 1, without its line end.
pub(super) fn line_of(text: &str, line: u32) -> &str {
    text.split('\n')
        .nth(line_number(line.saturating_sub(1)))
        .map_or("", |found| found.strip_suffix('\r').unwrap_or(found))
}

/// The place in the protocol's terms. A place past the end of its line, or of the text, is
/// put at the end.
pub(super) fn to_spot(text: &str, position: Position) -> Spot {
    let line = line_of(text, position.line);
    let skip = line_number(position.col.saturating_sub(1));
    let units: usize = line.chars().take(skip).map(char::len_utf16).sum();
    Spot {
        line: position.line.saturating_sub(1),
        character: u32::try_from(units).unwrap_or(u32::MAX),
    }
}

/// The compiler's place for a place of the protocol. A column in the middle of a character
/// that takes two units is the character's start; one past the end of the line is the end.
pub(super) fn from_spot(text: &str, spot: Spot) -> Position {
    let line = line_of(text, spot.line.saturating_add(1));
    let mut units = 0_usize;
    let mut chars = 0_u32;
    let wanted = line_number(spot.character);
    for found in line.chars() {
        if units + found.len_utf16() > wanted {
            break;
        }
        units += found.len_utf16();
        chars += 1;
    }
    Position {
        line: spot.line.saturating_add(1),
        col: chars + 1,
    }
}

/// Whether `found` can be in a name.
pub(super) fn is_word(found: char) -> bool {
    found.is_alphanumeric() || found == '_'
}

/// A name in a line, with the columns it covers, counted from 1 and ending after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Word {
    pub(super) text: String,
    pub(super) start: u32,
    pub(super) end: u32,
}

/// The name that starts at or contains the character at `col` of `line`.
pub(super) fn word_at(line: &str, col: u32) -> Option<Word> {
    let chars: Vec<char> = line.chars().collect();
    let index = line_number(col.saturating_sub(1)).min(chars.len());
    let on_word = |at: usize| chars.get(at).copied().is_some_and(is_word);
    // the cursor can sit just after a name, as it does at the end of one
    let at = if on_word(index) {
        index
    } else if index > 0 && on_word(index - 1) {
        index - 1
    } else {
        return None;
    };
    let mut start = at;
    while start > 0 && on_word(start - 1) {
        start -= 1;
    }
    let mut end = at;
    while on_word(end) {
        end += 1;
    }
    Some(Word {
        text: chars[start..end].iter().collect(),
        start: u32::try_from(start).ok()? + 1,
        end: u32::try_from(end).ok()? + 1,
    })
}

/// The column where the name ends that starts at `col`, or one character on if there is none.
pub(super) fn end_of_word(line: &str, col: u32) -> u32 {
    let skip = line_number(col.saturating_sub(1));
    let length = line
        .chars()
        .skip(skip)
        .take_while(|found| is_word(*found))
        .count();
    col + u32::try_from(length.max(1)).unwrap_or(1)
}

/// Where the first name after `from` is that is not one of `skip`, searching on from line to
/// line. `from` is the start of an item.
pub(super) fn name_after(text: &str, from: Position, skip: &[&str]) -> Option<Word> {
    let mut col = from.col;
    for line_index in from.line..from.line.saturating_add(4) {
        let line = line_of(text, line_index);
        loop {
            let chars: Vec<char> = line.chars().collect();
            let start = chars
                .iter()
                .enumerate()
                .skip(line_number(col.saturating_sub(1)))
                .find(|(_, found)| is_word(**found))
                .map(|(index, _)| index);
            let Some(start) = start else { break };
            let word = word_at(line, u32::try_from(start).ok()? + 1)?;
            if !skip.contains(&word.text.as_str()) {
                return Some(word);
            }
            col = word.end;
        }
        col = 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "proc é() {}\nlet 😀x = ñ;\r\nlast";

    #[test]
    fn a_column_of_characters_becomes_a_column_of_utf16_units() {
        let at = |line, col| to_spot(TEXT, Position { line, col });
        assert_eq!(
            at(1, 1),
            Spot {
                line: 0,
                character: 0
            }
        );
        assert_eq!(
            at(1, 8),
            Spot {
                line: 0,
                character: 7
            },
            "é is one unit"
        );
        assert_eq!(
            at(2, 5),
            Spot {
                line: 1,
                character: 4
            },
            "before the emoji"
        );
        assert_eq!(
            at(2, 6),
            Spot {
                line: 1,
                character: 6
            },
            "the emoji takes two units"
        );
        assert_eq!(
            at(3, 5),
            Spot {
                line: 2,
                character: 4
            }
        );
    }

    #[test]
    fn a_column_of_units_becomes_a_column_of_characters() {
        let at = |line, character| from_spot(TEXT, Spot { line, character });
        assert_eq!(at(0, 0), Position { line: 1, col: 1 });
        assert_eq!(at(1, 6), Position { line: 2, col: 6 });
        assert_eq!(
            at(1, 5),
            Position { line: 2, col: 5 },
            "inside the emoji: its start"
        );
        assert_eq!(
            at(1, 99),
            Position { line: 2, col: 12 },
            "past the end: the end"
        );
        assert_eq!(
            at(9, 0),
            Position { line: 10, col: 1 },
            "past the text: a line past it"
        );
    }

    #[test]
    fn the_two_directions_agree_on_every_character() {
        for (index, line) in TEXT.split('\n').enumerate() {
            let line = line.strip_suffix('\r').unwrap_or(line);
            for col in 1..=u32::try_from(line.chars().count()).unwrap() + 1 {
                let position = Position {
                    line: u32::try_from(index).unwrap() + 1,
                    col,
                };
                assert_eq!(from_spot(TEXT, to_spot(TEXT, position)), position);
            }
        }
    }

    #[test]
    fn a_word_is_found_under_and_just_after_the_cursor() {
        let word =
            |col| word_at("let ñame = 1;", col).map(|found| (found.text, found.start, found.end));
        assert_eq!(word(5), Some(("ñame".into(), 5, 9)));
        assert_eq!(word(7), Some(("ñame".into(), 5, 9)));
        assert_eq!(word(9), Some(("ñame".into(), 5, 9)), "just after");
        assert_eq!(word(10), None, "on a space between names");
        assert_eq!(word_at("", 1), None);
    }

    #[test]
    fn the_name_of_an_item_is_found_after_its_keywords() {
        let text = "pub proc  main() {}";
        let found = name_after(text, Position { line: 1, col: 1 }, &["pub", "proc"]).unwrap();
        assert_eq!((found.text.as_str(), found.start), ("main", 11));
        let split = "pub\nproc\nmain() {}";
        let found = name_after(split, Position { line: 1, col: 1 }, &["pub", "proc"]).unwrap();
        assert_eq!((found.text.as_str(), found.start), ("main", 1));
        assert!(name_after("pub proc", Position { line: 1, col: 1 }, &["pub", "proc"]).is_none());
    }

    #[test]
    fn the_end_of_a_name_for_an_error_is_the_name_or_one_character() {
        assert_eq!(end_of_word("let ñame = 1;", 5), 9);
        assert_eq!(end_of_word("a + b", 3), 4, "a symbol is one character");
        assert_eq!(end_of_word("", 1), 2);
    }
}
