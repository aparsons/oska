# A dependency approval covers its whole subgraph, and packages come from a package cache

- **Status:** Accepted (2026-11-28), for the dependencies and lockfile spec. Amends [ADR 0010](0010-packages-are-git-urls-resolved-by-minimal-version-selection.md). The note behind it is [docs/research/2026-11-language-feature-comparison.md](../research/2026-11-language-feature-comparison.md).

ADR 0010 records the authority approved for each direct dependency but does not say what happens when a dependency of that dependency widens. The approval for a direct dependency covers its whole subgraph: the authority is counted over the dependency and everything it pulls in, so a widening anywhere below it fails the build until someone approves it. This keeps the manifest short, and a widening stays visible at the one place a person reviews it.

The build reads packages from a **package cache**, a local directory keyed by package URL and version tag, and never from the network. Fetching from git fills the cache, and ships as a second step after resolution, the lockfile and approval. There is no path dependency: a package is always named by its URL.

## Options considered

- **One approval per package in the graph.** Rejected: more review work, and an approval would no longer say what the direct dependency can do as a whole.
- **Path dependencies for the first slice.** Rejected: a new manifest form that published packages must not use, which ADR 0010 avoids by naming every package by its URL.

## Consequences

- Resolution, the lockfile and authority approval can be built and tested with fixture caches on every platform, before the git client is used for packages.
- The fetch step has one job: fill the cache, then hand over to the same code.
