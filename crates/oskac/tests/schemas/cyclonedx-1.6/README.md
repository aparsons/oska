# CycloneDX 1.6 JSON schemas

`tests/crypto_report.rs` checks the `oskac crypto` report against these files.

- Source: <https://github.com/CycloneDX/specification>, tag `1.6.2` (commit `e833d732337dd33aceb45ff1991f896796f1e5e7`), the files of `schema/` and the root `LICENSE`.
- Fetched: 2026-12-31, from `https://raw.githubusercontent.com/CycloneDX/specification/1.6.2/`.
- Licence: Apache-2.0 (`LICENSE`), Copyright (c) OWASP Foundation.
- Unchanged. To update, fetch the same paths at a newer tag and change the hashes below.

| File | SHA-256 |
| --- | --- |
| `bom-1.6.schema.json` | `18f57f7482593bad9f21b4feed09084640cbeff419d62ad5090c5ceccca5b37d` |
| `spdx.schema.json` | `c41917196639055e9f9670811bac23ef777732144f3ff5a2f39686f61580dbe6` |
| `jsf-0.82.schema.json` | `8bae002c25e723db7ee1f26afde680ae1a2b1a8f6b4b4b0fd65dc3becb090aae` |
| `LICENSE` | `6c29f22a4a7385285c6f579ec9f33c5e989f00739d6b257243a0b082ec9447ae` |

The tests read them with `tests/common/json_schema.rs`, a validator of the part of JSON Schema draft 7 that a report reaches. The workspace takes no crates from outside the repo. A report that reaches a keyword the validator does not know, such as `pattern` or `format`, fails the test: add the keyword then.
