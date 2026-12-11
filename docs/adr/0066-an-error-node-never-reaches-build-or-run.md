# An error node never reaches build or run

The parser stops at the first syntax error today, so every tool that reads a tree can assume the tree is whole. Parser recovery ([#1222](https://github.com/aparsons/oska/issues/1222)) changes that: a tree can hold an [error node](../../GLOSSARY.md) for text the parser could not read, so the language server and `oskac check` can keep working on the rest of a broken file. We decided that a tree with an error node is for reading only. `oskac build`, `oskac run` and the test runner refuse any program that has one, `oskac fmt` and `oskac fix` refuse the file and change nothing, and the checker reports no type error for code inside an error node, so a wrong repair cannot cause a misleading follow-on error. The AST export refuses such a file unless `--recover` is given, and then it adds an `error` node kind under the same `ast_version`, as its additive-only rule allows.

The alternative was recovery only inside the language server, with `oskac check` still stopping at the first error. We chose one parser everywhere because two parse paths drift, and because an agent that runs `oskac check` sees every syntax error in one run. The cost is that the rule above is a soundness invariant: one path that lets an error node through to code generation or evaluation would run text the author never wrote. Because of that, the rule is tested at each entry point, and the mutation sweep over the repo's valid `.osk` files checks that no broken copy builds.

## Consequences

- Golden files for `oskac check` change where a file has several syntax errors.
- Each new tool that reads the tree decides what it does with an error node, and defaults to refusing.
- Research: `docs/research/2026-12-language-server.md`.
