/**
 * Gruv, as far as the compiler reads it, plus `func` and `raw` without `proc`, which are decided.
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
  ],

  rules: {
    source_file: ($) => repeat($._item),

    _item: ($) =>
      choice(
        $.import_declaration,
        $.raw_block,
        $.struct_definition,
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
        "{",
        optional(commaSeparated($.field_declaration)),
        "}",
      ),

    field_declaration: ($) => seq(field("name", $.identifier), ":", field("type", $.type)),

    ability_declaration: ($) =>
      seq(field("type", $._type_identifier), "has", field("ability", $._type_identifier), ";"),

    function_definition: ($) =>
      seq(optional("pub"), choice("proc", "func"), $._signature, field("body", $.block)),

    raw_function_definition: ($) =>
      seq(optional("pub"), "raw", optional("proc"), $._signature, $._c_body),

    _signature: ($) =>
      seq(field("name", $.identifier), $.parameters, optional(field("return_type", $.type))),

    parameters: ($) => seq("(", optional(commaSeparated($.parameter)), ")"),

    parameter: ($) => seq(field("name", $.identifier), ":", field("type", $.type)),

    type: ($) =>
      seq(
        optional(seq(choice("@", "&"), optional("mut"))),
        optional("*"),
        optional(seq(field("module", $.identifier), "::")),
        field("name", $._type_identifier),
      ),

    _type_identifier: ($) => alias($.identifier, $.type_identifier),

    block: ($) => seq("{", repeat($._statement), "}"),

    _statement: ($) =>
      choice(
        $.let_statement,
        $.return_statement,
        $.break_statement,
        $.continue_statement,
        $.if_statement,
        $.while_statement,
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

    break_statement: (_) => seq("break", ";"),

    continue_statement: (_) => seq("continue", ";"),

    if_statement: ($) =>
      seq(
        "if",
        field("condition", $._expression),
        field("consequence", $.block),
        optional(seq("else", field("alternative", choice($.if_statement, $.block)))),
      ),

    while_statement: ($) =>
      seq(
        "while",
        field("condition", $._expression),
        optional(seq(":", "(", field("step", choice($.assignment, $._expression)), ")")),
        field("body", $.block),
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
        $.struct_literal,
        $.parenthesized_expression,
        $.unary_expression,
        $.binary_expression,
      ),

    scoped_identifier: ($) =>
      seq(field("module", $.identifier), "::", field("name", $.identifier)),

    call_expression: ($) =>
      prec(
        PRECEDENCE.postfix,
        seq(field("function", choice($.identifier, $.scoped_identifier)), $.arguments),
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

    arguments: ($) => seq("(", optional(commaSeparated($._expression)), ")"),

    struct_literal: ($) =>
      seq(
        optional(seq(field("module", $.identifier), "::")),
        field("name", $._type_identifier),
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
          choice("-", "!", seq(choice("@", "&"), optional("mut"))),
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
