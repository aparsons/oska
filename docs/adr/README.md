# Architecture decision records

Each file here is one decision, named `NNNN-<decision>.md`. Read the glossary first (`GLOSSARY.md`), then the records for the area you change (`docs/agents/domain.md`).

## Numbers have gaps

A number is reserved when a spec plans its record, and the file lands only when its pull request merges. Parallel branches can therefore merge out of order. A gap in the list does not mean that a record was lost or deleted.

As of 2026-12-14 these numbers are reserved and not yet merged:

| Numbers | Held by |
| --- | --- |
| 0035 | Core library (#660) |
| 0037 to 0039 | Web services (#826) |
| 0081 | Agent store handles, toolset and projections (#1127, spec #1074); lands with its pull request |
| 0082 | A key is moved, never copied (#1359, spec #1358); the general use-once rule is folded in (2026-12-21) |

The next free number is 0085 (0083 and 0084 are this change; the highest record merged is 0081; 0033, 0036 and 0046 have merged, and the numbers 0048 to 0051, 0058, 0069 and 0073 to 0077 are not in this directory). When a spec reserves numbers, add its row here. Delete the row when its records merge.
