use proptest::prelude::*;

use crate::{ast, lexer, parser};

fn parse(source: &str) -> ast::Module {
    parser::parse(&lexer::lex(source).unwrap()).unwrap()
}

/// A few structs, each holding fields that may be numbers, other structs or a struct of the
/// other file, so that cycles, private types and bad `Copy` all come up.
fn file(other: &'static str) -> impl Strategy<Value = String> {
    let field_type = prop::sample::select(vec![
        "i32".to_owned(),
        "bool".to_owned(),
        "@mut u8".to_owned(),
        "&A".to_owned(),
        "A".to_owned(),
        "B".to_owned(),
        format!("{other}::A"),
        format!("{other}::B"),
        "Missing".to_owned(),
    ]);
    let item = (
        prop::sample::select(vec!["A", "B"]),
        prop::sample::select(vec!["", "pub ", "pub open ", "open "]),
        prop::collection::vec(field_type, 0..3),
        any::<bool>(),
    )
        .prop_map(move |(name, prefix, fields, copy)| {
            let fields: Vec<String> = fields
                .iter()
                .enumerate()
                .map(|(index, ty)| format!("f{index}: {ty}"))
                .collect();
            let copy = if copy {
                format!("{name} has Copy;")
            } else {
                String::new()
            };
            format!("{prefix}struct {name} {{ {} }} {copy}", fields.join(", "))
        });
    prop::collection::vec(item, 0..4)
        .prop_map(move |items| format!("import {other}; {}", items.join(" ")))
}

proptest! {
    #[test]
    fn any_structs_declare_or_error(first in file("second"), second in file("first")) {
        let (first, second) = (parse(&first), parse(&second));
        // success runs the invariant check inside `declare`
        drop(super::declare(&[("first", &first), ("second", &second)]));
    }
}
