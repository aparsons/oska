# Look-alike checks use Unicode security data generated from UTS #39 and pinned

- **Status:** Accepted (2026-12-06), for the knowledge graph spec (`std.rdf` with SHACL-core). It needs Adam's merge, because it reverses one choice in [ADR 0044](0044-regular-expressions-are-linear-time-and-a-pattern-is-a-structural-position.md).

The `Iri` validator refuses look-alike names, as the N-Quads specification warns that similar-looking characters and combining marks can mislead a reader. Telling a look-alike from a real name needs data that Rust's standard library does not have: which script a character is in, and which characters can be confused. [ADR 0044](0044-regular-expressions-are-linear-time-and-a-pattern-is-a-structural-position.md) took its class data from the pinned Rust and kept `std.regex` to the six properties Rust provides, so as to add no download and no second data source.

**Decision.** The look-alike data comes from Unicode Technical Standard #39, "Unicode Security Mechanisms", published by the Unicode Consortium. The tables are generated from one pinned Unicode version, committed to the repo, and spliced by a script in the way `scripts/bump-rust.sh` already splices the Rust tables. A data test fails if the committed tables differ from what the generator makes. The pinned version moves only when the script is run on purpose, and the release notes say so.

**Why.** The data is the standard's, so a refusal can be traced to a published rule, and a person can audit it. A hand-written script table would be approximate and would drift from Unicode. Refusing every non-ASCII host would be simpler but would cover only host names, and would leave look-alikes in path segments, which also name things in a graph.

**Trade-off.** This is a second data source and a download step in a maintenance script, which ADR 0044 avoided for regular expressions. It is accepted here because no property in Rust's standard library can answer the question. The cost is table size, a licence check, and refusing some real names that the rules treat as risky.

## Open items for the spec

- Read UTS #39 itself and fix the exact rule (which restriction level, which data files). This record does not choose them.
- Confirm that the Unicode Consortium's terms for the data files fit Oska's Apache-2.0 licence, and add any notice that they require to `NOTICE`.
- Measure the table size and the validator's cost per character before the API is public.

## Consequences

- The glossary entry **Iri** refers to this record.
- A change to which rule the validator uses, or to the pinned Unicode version policy, amends this record.
