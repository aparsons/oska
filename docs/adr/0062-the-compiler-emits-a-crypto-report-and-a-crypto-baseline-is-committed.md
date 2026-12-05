# The compiler emits a crypto report, and a crypto baseline is committed

A person who wants to audit post-quantum use needs to know which algorithms a program can reach, where, and whether the policy allows them. The authority report says what code may touch, not which algorithms it runs, and the compliance reports describe a released version ([ADR 0017](0017-compliance-reports-are-self-assessments.md)). The compiler now emits a separate **crypto report**: a CycloneDX CBOM of every algorithm and parameter set the program can reach, found from the static call graph, with its call site, its NIST quantum level, whether it is quantum-vulnerable, and the verdict of the **algorithm policy** ([ADR 0061](0061-tls-offers-ml-kem-by-default-and-the-algorithm-policy-follows-nist-ir-8547.md)).

A **crypto baseline** is a saved crypto report, committed with the program. A later report that adds, removes or downgrades an algorithm shows as a diff in review, and updating the baseline is how a change is approved, as with the authority baseline. The policy check fails the build for an algorithm past its fail date and warns for one past its warn date. Both outputs use stable error codes and JSON, so an agent can act on them.

## Why

A standard format lets outside tools read the report, a baseline puts a crypto change in front of a reviewer, and a build gate makes the policy more than advice. The report is an output of the compiler, not a self-assessment, so it states what the code reaches and nothing about how well the code does it.

## Considered options

- **Fold crypto into the authority report and baseline.** Rejected: it mixes two questions, and the authority report is not a standard format that other tools read.
- **A compliance report only.** Rejected: it describes a release, so it cannot gate a build or show a diff.

## Consequences

- The call graph must know which `std` function uses which algorithm, so each primitive declares its algorithm and parameter set.
- A second baseline file is committed beside the authority baseline.
