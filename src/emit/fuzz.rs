use std::{
    env, fs,
    process::{self, Command},
};

use proptest::prelude::*;

use crate::{
    ast,
    check::{self, ir},
    lexer, parser,
};

/// An `i32` expression over the variables `a` and `p_main`, at most a few levels deep.
fn expression() -> impl Strategy<Value = String> {
    let leaf = prop::sample::select(vec![
        "a",
        "p_main",
        "0",
        "1",
        "2147483647",
        "other::helper()",
    ])
    .prop_map(str::to_owned);
    leaf.prop_recursive(4, 24, 2, |inner| {
        let op = prop::sample::select(vec!["+", "+%", "-", "*", "/", "%"]);
        prop_oneof![
            (inner.clone(), op, inner.clone())
                .prop_map(|(left, op, right)| format!("({left} {op} {right})")),
            inner.prop_map(|operand| format!("(-{operand})")),
        ]
    })
}

/// [`expression`] as a value to return. A variable on its own has to say what happens to it there,
/// while an operator reads it in place.
fn returned_value() -> impl Strategy<Value = String> {
    expression().prop_map(|value| match &*value {
        "a" | "p_main" => format!("{value}.copy()"),
        _ => value,
    })
}

fn module(name: &str, source: &str, declarations: &check::Declarations) -> ir::Module {
    let parsed = parse(source);
    let checked = check::procs(name, &parsed, declarations).unwrap();
    ir::Module {
        name: name.into(),
        path: format!("{name}.gruv").into(),
        imports: parsed
            .imports
            .iter()
            .map(|import| import.name.clone())
            .collect(),
        raws: Box::default(),
        procs: checked,
    }
}

fn parse(source: &str) -> ast::Module {
    parser::parse(&lexer::lex(source).unwrap()).unwrap()
}

fn c_compiler_errors(files: &[super::File]) -> String {
    let folder = env::temp_dir().join(format!("gruv-emit-fuzz-{}", process::id()));
    fs::create_dir_all(&folder).unwrap();
    let mut command = Command::new("cc");
    command.args(["-std=c23", "-fsyntax-only", "-w"]);
    for file in files {
        let path = folder.join(&*file.name);
        fs::write(&path, &*file.contents).unwrap();
        if path.extension().is_some_and(|extension| extension == "c") {
            command.arg(path);
        }
    }
    let output = command.output().unwrap();
    fs::remove_dir_all(&folder).unwrap();
    if output.status.success() {
        return String::new();
    }
    String::from_utf8_lossy(&output.stderr).into_owned()
}

proptest! {
    // every case starts a C compiler, so this runs an eighth of the configured cases
    #![proptest_config(ProptestConfig::with_cases(ProptestConfig::default().cases / 8))]

    #[test]
    fn generated_c_compiles(value in returned_value()) {
        let main = format!(
            "import other;
             proc main() @i32 {{
                 let mut a = 5;
                 let p_main = 2;
                 while a < 9 : (a += 1) {{ if a == 7 {{ continue; }} }}
                 return {value};
             }}"
        );
        let other = "pub proc helper() @i32 { return hidden(); } proc hidden() @i32 { return 3; }";
        let (main_ast, other_ast) = (parse(&main), parse(other));
        let declarations = check::declare(&[("main", &main_ast), ("other", &other_ast)]).unwrap();
        let types = declarations.types();
        let files = super::emit(
            &module("main", &main, &declarations),
            &[module("other", other, &declarations)],
            types.view(),
        )
        .files;
        prop_assert_eq!(c_compiler_errors(&files), "");
    }
}
