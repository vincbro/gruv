// Finds the C text of a `raw`: everything up to the `}` that closes it. Braces in C strings,
// characters and comments don't count, which is the same rule the compiler's lexer follows.

#include "tree_sitter/parser.h"

enum TokenType { C_CODE, ERROR_SENTINEL };

void *tree_sitter_gruv_external_scanner_create(void) { return NULL; }

void tree_sitter_gruv_external_scanner_destroy(void *payload) {}

unsigned tree_sitter_gruv_external_scanner_serialize(void *payload, char *buffer) { return 0; }

void tree_sitter_gruv_external_scanner_deserialize(void *payload, const char *buffer,
                                                   unsigned length) {}

static bool is_space(int32_t c) { return c == ' ' || c == '\t' || c == '\r' || c == '\n'; }

// A string or a character literal, from its opening quote. It ends on its line.
static void quoted(TSLexer *lexer, int32_t quote) {
  lexer->advance(lexer, false);
  while (!lexer->eof(lexer) && lexer->lookahead != quote && lexer->lookahead != '\n') {
    if (lexer->lookahead == '\\') {
      lexer->advance(lexer, false);
    }
    lexer->advance(lexer, false);
  }
  if (lexer->lookahead == quote) {
    lexer->advance(lexer, false);
  }
}

// A comment, or a lone `/`, from the `/`.
static void slash(TSLexer *lexer) {
  lexer->advance(lexer, false);
  if (lexer->lookahead == '/') {
    while (!lexer->eof(lexer) && lexer->lookahead != '\n') {
      lexer->advance(lexer, false);
    }
  } else if (lexer->lookahead == '*') {
    lexer->advance(lexer, false);
    bool star = false;
    while (!lexer->eof(lexer) && !(star && lexer->lookahead == '/')) {
      star = lexer->lookahead == '*';
      lexer->advance(lexer, false);
    }
    lexer->advance(lexer, false);
  }
}

bool tree_sitter_gruv_external_scanner_scan(void *payload, TSLexer *lexer,
                                            const bool *valid_symbols) {
  // every symbol is valid while the parser recovers from an error, and then this is not C
  if (!valid_symbols[C_CODE] || valid_symbols[ERROR_SENTINEL]) {
    return false;
  }
  while (is_space(lexer->lookahead)) {
    lexer->advance(lexer, true);
  }

  unsigned depth = 0;
  bool found = false;
  while (!lexer->eof(lexer)) {
    int32_t c = lexer->lookahead;
    if (c == '}' && depth == 0) {
      break;
    }
    if (c == '"' || c == '\'') {
      quoted(lexer, c);
    } else if (c == '/') {
      slash(lexer);
    } else {
      if (c == '{') {
        depth++;
      } else if (c == '}') {
        depth--;
      }
      lexer->advance(lexer, false);
    }
    // the token ends at the last character that is not a space
    if (!is_space(c)) {
      lexer->mark_end(lexer);
      found = true;
    }
  }

  lexer->result_symbol = C_CODE;
  return found;
}
