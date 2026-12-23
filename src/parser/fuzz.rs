use proptest::prelude::*;

use crate::lexer;

/// Fragments that get far into the parser far more often than random text does.
pub(crate) fn token_soup() -> impl Strategy<Value = String> {
    let fragment = prop::sample::select(vec![
        "proc", "main", "f", "x", "(", ")", "{", "}", ":", ";", ",", "i32", "u8", "bool", "let",
        "mut", "=", "+=", "if", "else", "while", "break", "continue", "return", "+", "+%", "-",
        "*", "/", "%", "<", "==", "&&", "||", "!", "0", "1", "256", "1.5", "true", "struct",
        "Point", "@", "&", ".", "::", "open", "has",
    ]);
    prop::collection::vec(fragment, 0..80).prop_map(|fragments| fragments.join(" "))
}

/// Whole statements, valid and not, since loose tokens almost never add up to one.
pub(crate) fn statement_soup() -> impl Strategy<Value = String> {
    let statement = prop::sample::select(vec![
        "break;",
        "continue;",
        "return;",
        "return 1;",
        "let x = 1;",
        "let mut x: u8 = 256;",
        "x += 1;",
        "x = true;",
        "main();",
        "nope();",
        "1;",
        "if x < 2 { break; }",
        "if true { let x = 1.5; } else { return; }",
        "while true { continue; }",
        "while x : (x += 1) { }",
        "let p = mut Point { x: 1, y: f(2) };",
        "p.x.y = 1;",
        "p.x += g(@p, &mut p.y, &p);",
        "@p.close();",
        "p.go().then(1);",
        "if (Point { x: 1 }).x == 1 { }",
        "let r = g(1, &p);",
        "let r: *c::void = h();",
        "let r: c::nope = h();",
        "release(r.copy());",
        "r + r;",
    ]);
    prop::collection::vec(statement, 0..6).prop_map(|statements| statements.join(" "))
}

proptest! {
    #[test]
    fn any_tokens_parse_or_error(source in token_soup()) {
        let tokens = lexer::lex(&source).unwrap();
        drop(super::parse(&tokens));
    }

    #[test]
    fn any_statements_parse(body in statement_soup()) {
        let tokens = lexer::lex(&format!("proc main() {{ {body} }}")).unwrap();
        prop_assert!(super::parse(&tokens).is_ok());
    }
}
