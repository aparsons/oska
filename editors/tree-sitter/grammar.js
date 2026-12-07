// SPDX-License-Identifier: Apache-2.0
// The template of grammar.js. editors/generate-tables.py fills each marked name
// in the lists below from the lexer's tables (`oskac lex --tables`); do not edit
// the generated grammar.js.
//
// This is a token-level grammar, made for highlighting: every Oska source file
// parses as a flat list of tokens, with strings, interpolations and attributes
// grouped. It does not parse expressions or declarations (the compiler's parser
// does, and the language server answers structure questions). Declaration names
// are found by the highlight queries from adjacent tokens.

const KEYWORDS = ["fn", "let", "var", "if", "else", "match", "return", "unsafe", "cap", "requires", "ensures", "implies", "scope", "struct", "enum", "trait", "impl", "pub", "use", "test", "self", "for", "in", "while", "break", "continue", "const"];
const CONSTANTS = ["true", "false"];
const OPERATORS = ["..", "?", "->", "=>", "+", "-", "*", "/", "%", "=", "==", "!", "!=", "<", "<=", ">", ">=", "&&", "||", "|", "&", "^", "~"];
const DELIMITERS = ["(", ")", "{", "}", "[", "]"];
const SEPARATORS = [",", ".", ":", "#", "@"];

module.exports = grammar({
  name: "oska",

  extras: ($) => [/\s/],

  // `fn` is a keyword and `fnord` is an identifier: the keywords are strings in
  // `keyword` and `constant`, which tree-sitter takes out of `identifier`.
  word: ($) => $.identifier,

  rules: {
    source_file: ($) => repeat($._token),

    _token: ($) =>
      choice(
        $.comment,
        $.sink_literal,
        $.string,
        $.float,
        $.integer,
        $.keyword,
        $.constant,
        $.identifier,
        $.operator,
        $.delimiter,
        $.separator,
      ),

    comment: (_) => token(seq("//", /[^\n]*/)),

    // An identifier that is not a keyword, immediately followed by a quote:
    // sql"..." . The lexer reads it as one token, and it never interpolates.
    sink_literal: ($) =>
      seq(field("tag", $.identifier), alias($._sink_body, $.string)),

    _sink_body: ($) =>
      seq(
        token.immediate('"'),
        repeat(choice($.escape_sequence, alias($._sink_content, $.string_content))),
        '"',
      ),

    _sink_content: (_) => token.immediate(prec(1, /[^"\\]+/)),

    string: ($) =>
      seq(
        '"',
        repeat(
          choice(
            $.escape_sequence,
            $.interpolation,
            alias($._string_content, $.string_content),
          ),
        ),
        '"',
      ),

    _string_content: (_) => token.immediate(prec(1, /[^"\\{]+/)),

    escape_sequence: (_) => token.immediate(/\\./),

    // `{name}` in a string: the tokens between the braces.
    interpolation: ($) =>
      seq(token.immediate("{"), repeat($._interpolated), "}"),

    _interpolated: ($) =>
      choice(
        $.float,
        $.integer,
        $.keyword,
        $.constant,
        $.identifier,
        $.operator,
        $.delimiter,
        $.separator,
      ),

    float: (_) =>
      token(
        choice(
          /[0-9][0-9_]*\.[0-9][0-9_]*([eE][+-]?[0-9][0-9_]*)?/,
          /[0-9][0-9_]*[eE][+-]?[0-9][0-9_]*/,
        ),
      ),

    integer: (_) => token(/[0-9][0-9_]*/),

    identifier: (_) => /[A-Za-z_][A-Za-z0-9_]*/,

    keyword: (_) => choice(...KEYWORDS),

    constant: (_) => choice(...CONSTANTS),

    operator: (_) => choice(...OPERATORS),

    delimiter: (_) => choice(...DELIMITERS),

    separator: (_) => choice(...SEPARATORS),
  },
});
