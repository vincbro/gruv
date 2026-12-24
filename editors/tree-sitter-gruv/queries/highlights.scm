; Where two patterns match the same text, the later one wins, so the general ones come first.

(identifier) @variable

(comment) @comment

(type_identifier) @type

(scoped_identifier
  module: (identifier) @type)

(type
  module: (identifier) @type)

(struct_literal
  module: (identifier) @type)

(struct_literal
  name: (type_identifier) @constructor)

(field_declaration
  name: (identifier) @property)

(variant_declaration
  name: (type_identifier) @constructor)

; `Shape::Circle`: the name after a capitalized path is a variant
(scoped_identifier
  module: (identifier) @type
  name: (identifier) @constructor
  (#match? @type "^[A-Z]"))

(scoped_identifier
  name: (identifier) @type
  variant: (identifier) @constructor)

(field_initializer
  name: (identifier) @property)

(field_expression
  field: (identifier) @property)

(function_definition
  name: (identifier) @function)

(raw_function_definition
  name: (identifier) @function)

(call_expression
  function: (identifier) @function)

(call_expression
  function: (scoped_identifier
    name: (identifier) @function))

(method_call_expression
  method: (identifier) @function)

(number) @constant.numeric

(boolean) @constant.builtin

(string) @string

(escape_sequence) @escape

[
  "break"
  "continue"
  "else"
  "enum"
  "func"
  "has"
  "if"
  "import"
  "is"
  "let"
  "match"
  "mut"
  "open"
  "proc"
  "pub"
  "raw"
  "return"
  "out"
  "defer"
  "struct"
  "while"
] @keyword

[
  "="
  "+="
  "-="
  "*="
  "/="
  "%="
  "=="
  "!="
  "<"
  "<="
  ">"
  ">="
  "&&"
  "||"
  "+"
  "+%"
  "-"
  "*"
  "/"
  "%"
  "!"
  "=>"
] @operator

; how a value is passed is the point of the language, so it stands out like a keyword
(type
  [
    "@"
    "&"
    "#"
    "*"
  ] @keyword.operator)

(unary_expression
  [
    "@"
    "&"
    "#"
  ] @keyword.operator)

[
  "("
  ")"
  "{"
  "}"
] @punctuation.bracket

[
  ","
  "."
  ":"
  "::"
  ";"
] @punctuation.delimiter

; the angle brackets of type parameters and type arguments are not comparisons
(type_parameters
  [
    "<"
    ">"
  ] @punctuation.bracket)

(type_arguments
  [
    "<"
    ">"
  ] @punctuation.bracket)

(type_parameter
  name: (type_identifier) @type.parameter)

(call_expression
  function: (identifier) @function
  (type_arguments))
