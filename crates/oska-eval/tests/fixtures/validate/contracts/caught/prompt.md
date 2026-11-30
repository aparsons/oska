This package has one function, `wrap_index` in `src/ring.osk`, that turns any whole number into a position in a list of a given length, going round the end, so that a list of 5 gives 2 for 7 and 4 for -1.

Implement `wrap_index` so that it keeps its `requires` and `ensures` clauses as they are, and add tests for it. `main` in `src/main.osk` prints the position of 7 in a list of 5.
