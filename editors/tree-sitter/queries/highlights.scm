; Highlight queries for Oska (spec #1223). The grammar is token-level, so
; names after a declaring keyword are found from adjacent tokens.

(comment) @comment
(string) @string
(string_content) @string
(escape_sequence) @string.escape
(sink_literal tag: (identifier) @function.macro)
(interpolation ["{" "}"] @punctuation.special)

(integer) @number
(float) @number.float
(constant) @constant.builtin.boolean
(keyword) @keyword

(operator) @operator
(delimiter) @punctuation.bracket
(separator) @punctuation.delimiter

; Capitalised names are types and capabilities (Fs, Net, List).
((identifier) @type
  (#match? @type "^[A-Z]"))

; `fn name` and `struct Name`.
((keyword) @_k . (identifier) @function
  (#eq? @_k "fn"))
((keyword) @_k . (identifier) @type
  (#any-of? @_k "struct" "enum" "trait"))

; `name(` is a call.
((identifier) @function.call . (delimiter) @_p
  (#eq? @_p "(")
  (#match? @function.call "^[a-z_]"))
