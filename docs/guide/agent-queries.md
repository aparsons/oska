# Asking the checker: context, obligations, effects, explain-type and verify

Five `oskac` commands answer a question about a program without you writing code and reading the errors. They are built for an agent, and a person can use them the same way. They check the program as `oskac check` does and read the result, so they never disagree with it.

| Question | Command |
| --- | --- |
| What names and types are in scope here? | `oskac context` |
| What is still open before the release check passes? | `oskac obligations` |
| What authority does this function have? | `oskac effects` |
| What is this type, and how do trust and classification flow through it? | `oskac explain-type` |
| Is this program ready? | `oskac verify` |

All five are read-only: they write no file (`oska.lock` included), run no program of yours, except that `oskac verify` runs your tests, and use no network. They work on a program that has errors and report what the checker could solve; the `errors` key of `context` and `explain-type` says how many diagnostics the program has. The output is the same bytes on every run: no timestamps, no absolute paths that you did not give.

Every command takes `--json`, which means the same as `--format=json`. Without it the facts print as text, except `oskac effects`, which always prints JSON. A lookup that fails prints `{"ok":false,"error":"<kind>","message":"..."}` with exit code 2, plus the names you may have meant. The exact shapes, key by key, are in the [checker reference](../checker.md#agent-queries), and a test keeps that page in step with the commands.

Do not confuse `oskac explain-type <Type>` with `oskac explain <code>`: the first says what a type is, the second explains a diagnostic code.

## What is in scope: `oskac context`

Before you write a function body, ask what you can use there:

```sh
oskac context src/main.osk --function report --json
oskac context src/main.osk --at 16:22 --json
```

`--function` takes the function's name as the authority report gives it, or the end of it when that is unambiguous (`main`). `--at` takes `[file:]line:column` and narrows the names to those in scope at that position. The answer lists the parameters and locals with their types, the items and imports of the module, the prelude and `std` names it can use, the capabilities it holds with their ceilings, the contracts that apply and each `todo()` with the type it must give. Use it instead of guessing a method name.

## What is open: `oskac obligations`

```sh
oskac obligations src/main.osk --json
```

The list is what `oskac check --release` would refuse, one entry per diagnostic, each with a `kind`, a `span` and a `next_step`. It is empty exactly when the release check passes, and it exits 0 either way: read the list, and keep `oskac check --release` as the gate. The `requires` key lists the `requires` clauses of the functions your code calls, which the program must meet at each call; they are not open obligations.

An entry with `"needs_human":true` is for a person. It is a place that needs a lowered classification, and an agent does not apply a repair for it. A `next_step` never suggests `assume_trusted` or `Declassify`.

## What a function can do: `oskac effects`

```sh
oskac effects src/main.osk
oskac effects src/main.osk --function report
```

It prints the authority part of `oskac check --format=json` (`functions`, `audit` and `attenuations`) as an object of its own, byte for byte as the check report lays them out. Use it to say what a change lets the program do, as the [agent guide](agent-guide.md#reading-the-authority-report) asks.

## What a type is: `oskac explain-type`

```sh
oskac explain-type Note src/main.osk --json
oskac explain-type std.sql.Db --json
```

It gives the definition, the fields or variants, the methods and traits, whether the type is a capability, and how trust and classification flow through each field. A bare name finds your program's type first, then the prelude, a primitive type, then `std`. A typo gives the closest names as `suggestions`.

## Is it ready: `oskac verify`

```sh
oskac verify src/main.osk --baseline=authority.json --json
```

It runs what exists and adds no rule: the release check, the authority baseline when you pass one, the contract counts and `oskac test`. Each part has a `status` and the `next` command to run.

The verdict is one of:

- `ok` (exit code 0): every part ran and passed.
- `incomplete` (exit code 0): nothing failed, but a part did not run. The top-level `reason` names it.
- `failed` (exit code 1): a release diagnostic, a failed test, an unreadable baseline or a `counterexample` contract.
- `widened` (exit code 3): the authority went past the baseline, as for `oskac check --baseline`.

**Today the verdict of a passing program is `incomplete`, not `ok`.** `verify` takes no base to compare a change with, so `guard` is always `not-run`; run [`oskac check --guard <base>`](cli-reference.md#weakening-guard) for that part. `oskac verify` never prints `ok` while a part did not run. Treat `incomplete` with exit code 0 as "nothing failed that could be checked", not as approval, and do not read exit code 0 alone as ready. Without `--baseline`, the `baseline` part is `not-run` as well.

## In the loop

A loop that uses them:

1. `oskac context` before you write a body, `oskac explain-type` before you call a method you are unsure of.
2. `oskac check`, `oskac fix`, `oskac test` as in the [agent guide](agent-guide.md#the-loop).
3. `oskac obligations` to see what remains before `oskac check --release`.
4. `oskac effects` to say what authority the change uses.
5. `oskac verify` before you finish; read the verdict and the part that is `not-run`.

The same five commands are listed in `oskac --help`, in the `AGENTS.md` template and in the Claude Code plugin's `oska` skill.
