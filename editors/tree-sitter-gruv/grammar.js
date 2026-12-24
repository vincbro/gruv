/**
 * Gruv, as far as the compiler reads it. A named `raw` has no `proc` in front of it.
 * It grows with the language. It is more lenient than the compiler: it only has to color.
 */

/// <reference types="tree-sitter-cli/dsl" />
// @ts-check

const PRECEDENCE = {
  or: 1,
  and: 2,
  compare: 3,
  add: 4,
  multiply: 5,
  unary: 6,
  postfix: 7,
};

/** A comma-separated list, with an optional trailing comma. */
const commaSeparated = (rule) => seq(rule, repeat(seq(",", rule)), optional(","));

export default grammar({
  name: "gruv",

  word: ($) => $.identifier,

  extras: ($) => [/\s/, $.comment],

  // the C text of a `raw`, which only a scanner can find the end of
  externals: ($) => [$.c_code, $._error_sentinel],

  // `Name {` starts a struct literal, except before the body of an `if` or a `while`
  conflicts: ($) => [
    [$._expression, $._type_identifier],
    [$.scoped_identifier, $._type_identifier],
    // `return` ends an arm, or it is followed by a value that an arm can start with
    [$.arm_return],
    // `a < b` compares, and `f<i32>(x)`, `Pair<i32, i32> { .. }` and `Opt<i32>::None` give type
    // arguments: only what follows the `>` tells them apart
    [$._expression, $._type_identifier, $.scoped_identifier, $.call_expression],
    [$._expression, $.call_expression],
    // `if f()? {` is a condition and a body, and `let n = f()? {` a handler block: only what
    // comes after the `{` tells them apart
    [$.try_expression],
  ],

  rules: {
    source_file: ($) => repeat($._item),

    _item: ($) =>
      choice(
        $.import_declaration,
        $.raw_block,
        $.struct_definition,
        $.enum_definition,
        $.ability_declaration,
        $.function_definition,
        $.raw_function_definition,
      ),

    import_declaration: ($) => seq("import", field("name", $.identifier), ";"),

    raw_block: ($) => seq("raw", $._c_body),

    _c_body: ($) => seq("{", optional($.c_code), "}"),

    struct_definition: ($) =>
      seq(
        optional("pub"),
        optional("open"),
        "struct",
        field("name", $._type_identifier),
        optional($.type_parameters),
        "{",
        optional(commaSeparated($.field_declaration)),
        "}",
      ),

    enum_definition: ($) =>
      seq(
        optional("pub"),
        "enum",
        field("name", $._type_identifier),
        optional($.type_parameters),
        "{",
        optional(commaSeparated($.variant_declaration)),
        "}",
      ),

    variant_declaration: ($) =>
      seq(
        field("name", $._type_identifier),
        optional(seq("(", optional(commaSeparated($.type)), ")")),
      ),

    field_declaration: ($) => seq(field("name", $.identifier), ":", field("type", $.type)),

    ability_declaration: ($) =>
      seq(
        field("type", $._type_identifier),
        optional($.type_parameters),
        "has",
        field("ability", $._type_identifier),
        ";",
      ),

    // `<T, U has Copy>`, and the `<A, B>` of a `has` clause
    type_parameters: ($) => seq("<", commaSeparated($.type_parameter), ">"),

    type_parameter: ($) =>
      seq(
        field("name", $._type_identifier),
        optional(seq("has", field("bound", $._type_identifier), repeat(seq("+", $._type_identifier)))),
      ),

    // `<i32, @Name>`, written after a type or a name in an expression
    type_arguments: ($) => seq("<", commaSeparated($.type), ">"),

    function_definition: ($) =>
      seq(optional("pub"), choice("proc", "func"), $._signature, field("body", $.block)),

    raw_function_definition: ($) =>
      seq(optional("pub"), "raw", $._signature, $._c_body),

    _signature: ($) =>
      seq(field("name", $.identifier), optional($.type_parameters), $.parameters, optional(field("return_type", $.type))),

    parameters: ($) => seq("(", optional(commaSeparated($.parameter)), ")"),

    parameter: ($) => seq(field("name", $.identifier), ":", field("type", $.type)),

    type: ($) =>
      seq(
        optional(choice(seq(choice("@", "&"), optional("mut")), "#")),
        optional("*"),
        optional(seq(field("module", $.identifier), "::")),
        field("name", $._type_identifier),
        optional($.type_arguments),
      ),

    _type_identifier: ($) => alias($.identifier, $.type_identifier),

    block: ($) => seq("{", repeat($._statement), "}"),

    _statement: ($) =>
      choice(
        $.let_statement,
        $.return_statement,
        $.out_statement,
        $.break_statement,
        $.continue_statement,
        $.if_statement,
        $.match_statement,
        $.while_statement,
        $.defer_statement,
        $.assignment_statement,
        $.expression_statement,
      ),

    let_statement: ($) =>
      seq(
        "let",
        optional("mut"),
        field("name", $.identifier),
        optional(seq(":", field("type", $.type))),
        "=",
        optional("mut"),
        field("value", $._expression),
        ";",
      ),

    return_statement: ($) => seq("return", optional($._expression), ";"),

    // the end of a handler block, which gives the value of the `?`
    out_statement: ($) => seq("out", $._expression, ";"),

    break_statement: (_) => seq("break", ";"),

    continue_statement: (_) => seq("continue", ";"),

    if_statement: ($) =>
      seq(
        "if",
        field("condition", $._expression),
        optional(seq("is", field("pattern", $.pattern))),
        field("consequence", $.block),
        optional(seq("else", field("alternative", choice($.if_statement, $.block)))),
      ),

    match_statement: ($) =>
      seq(
        "match",
        field("value", $._expression),
        "{",
        repeat($.match_arm),
        "}",
      ),

    match_arm: ($) =>
      seq(
        field("pattern", $.pattern),
        "=>",
        field("body", choice($.block, $._arm_statement)),
        optional(","),
      ),

    // the statement of an arm without braces has no `;`
    _arm_statement: ($) =>
      choice(
        alias($.arm_return, $.return_statement),
        alias("break", $.break_statement),
        alias("continue", $.continue_statement),
        $.assignment,
        $._expression,
      ),

    arm_return: ($) => seq("return", optional($._expression)),

    pattern: ($) =>
      seq(
        field("variant", $.scoped_identifier),
        optional(seq("(", optional(commaSeparated($.identifier)), ")")),
      ),

    while_statement: ($) =>
      seq(
        "while",
        field("condition", $._expression),
        optional(seq(":", "(", field("step", choice($.assignment, $._expression)), ")")),
        field("body", $.block),
      ),

    // `defer @x.free();`, `defer { .. }` or `defer (&output) { .. }`
    defer_statement: ($) =>
      choice(
        prec(1, seq("defer", "(", "&", field("output", $.identifier), ")", field("body", $.block))),
        seq("defer", choice(field("body", $.block), $.assignment_statement, $.expression_statement)),
      ),

    assignment_statement: ($) => seq($.assignment, ";"),

    assignment: ($) =>
      seq(
        field("left", $._expression),
        field("operator", choice("=", "+=", "-=", "*=", "/=", "%=")),
        field("right", $._expression),
      ),

    expression_statement: ($) => seq($._expression, ";"),

    _expression: ($) =>
      choice(
        $.identifier,
        $.scoped_identifier,
        $.number,
        $.boolean,
        $.string,
        $.call_expression,
        $.method_call_expression,
        $.field_expression,
        $.try_expression,
        $.struct_literal,
        $.parenthesized_expression,
        $.unary_expression,
        $.binary_expression,
      ),

    // `shapes::Pair`, `Shape::Circle`, `Opt<i32>::None`, `shapes::Opt<i32>::None`
    scoped_identifier: ($) =>
      choice(
        seq(
          field("module", $.identifier),
          "::",
          field("name", $.identifier),
          optional(seq("::", field("variant", $.identifier))),
        ),
        seq(
          field("module", $.identifier),
          $.type_arguments,
          "::",
          field("name", $.identifier),
        ),
        seq(
          field("module", $.identifier),
          "::",
          field("enum", $.identifier),
          $.type_arguments,
          "::",
          field("variant", $.identifier),
        ),
      ),

    call_expression: ($) =>
      prec.dynamic(
        1,
        seq(
          field("function", choice($.identifier, $.scoped_identifier)),
          optional($.type_arguments),
          $.arguments,
        ),
      ),

    method_call_expression: ($) =>
      prec(
        PRECEDENCE.postfix,
        seq(
          field("receiver", $._expression),
          ".",
          field("method", $.identifier),
          $.arguments,
        ),
      ),

    field_expression: ($) =>
      prec(
        PRECEDENCE.postfix,
        seq(field("value", $._expression), ".", field("field", $.identifier)),
      ),

    // `value?`, `value? { .. }` and `value? (rest) { .. }`
    try_expression: ($) =>
      prec(
        PRECEDENCE.postfix,
        seq(field("value", $._expression), "?", optional(field("handler", $.handler))),
      ),

    handler: ($) => seq(optional(seq("(", field("rest", $.identifier), ")")), field("body", $.block)),

    arguments: ($) => seq("(", optional(commaSeparated($._expression)), ")"),

    struct_literal: ($) =>
      seq(
        optional(seq(field("module", $.identifier), "::")),
        field("name", $._type_identifier),
        optional($.type_arguments),
        "{",
        commaSeparated($.field_initializer),
        "}",
      ),

    field_initializer: ($) =>
      seq(field("name", $.identifier), ":", field("value", $._expression)),

    parenthesized_expression: ($) => seq("(", $._expression, ")"),

    unary_expression: ($) =>
      prec(
        PRECEDENCE.unary,
        seq(
          choice("-", "!", "#", seq(choice("@", "&"), optional("mut"))),
          field("operand", $._expression),
        ),
      ),

    binary_expression: ($) => {
      const table = [
        [PRECEDENCE.or, "||"],
        [PRECEDENCE.and, "&&"],
        [PRECEDENCE.compare, choice("==", "!=", "<", "<=", ">", ">=")],
        [PRECEDENCE.add, choice("+", "+%", "-")],
        [PRECEDENCE.multiply, choice("*", "/", "%")],
      ];
      return choice(
        ...table.map(([precedence, operator]) =>
          prec.left(
            precedence,
            seq(
              field("left", $._expression),
              field("operator", operator),
              field("right", $._expression),
            ),
          ),
        ),
      );
    },

    identifier: (_) => /[A-Za-z_][A-Za-z0-9_]*/,

    number: (_) => /[0-9][0-9_]*(\.[0-9][0-9_]*)?/,

    boolean: (_) => choice("true", "false"),

    string: ($) =>
      seq('"', repeat(choice(token.immediate(prec(1, /[^"\\\n]+/)), $.escape_sequence)), '"'),

    escape_sequence: (_) => token.immediate(/\\./),

    comment: (_) => token(seq("//", /.*/)),
  },
});
