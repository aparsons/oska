# How could the Oska programming language support the building, operating, and maintenance of knowledge graphs and ontologies?

Date of access: 2026-11-27

Every claim about a standard cites the page that owns it. Claims about Oska cite the repository's own docs ([GLOSSARY.md](../../GLOSSARY.md), [ADR 0029](../adr/0029-classification-is-a-flag-on-text-and-bytes-with-sink-ceilings.md)). Lines that start with "Inference:" are this note's own conclusions, not facts from a source. Sizes are rough guesses in lines of Oska, not measured.

## Short answer

Inference: Oska is a good host for a knowledge-graph toolchain at the edges (ingest, validate, sign, audit) and a poor candidate for the core (reasoner, large store) for now. Its untrusted-text flag, capabilities, `Budget`, and `Map` with insertion order already match the three hard problems of LLM-built graphs: untrusted extraction, bounded authority, and reproducible output. Start with a strict N-Triples/N-Quads codec, a graph value type, a SHACL-core validator, and canonical hashing. Do not build an OWL reasoner or a SPARQL engine first.

## 1. The standards that own the facts

| Area | Fact | Source |
|---|---|---|
| RDF 1.1 | A graph is a set of triples (subject: IRI or blank node; predicate: IRI; object: IRI, literal or blank node). A dataset is one default graph plus zero or more named graphs. Two graphs are isomorphic when a mapping of blank nodes preserves every triple. | [RDF 1.1 Concepts](https://www.w3.org/TR/rdf11-concepts/) |
| RDF 1.2 | Still a Candidate Recommendation Draft (16 Nov 2026), so not final. It adds triple terms (a triple as an object) and directional language-tagged strings. | [RDF 1.2 Concepts](https://www.w3.org/TR/rdf12-concepts/) |
| RDFS | Gives `rdfs:Class`, `subClassOf`, `domain`, `range`. Domain and range say resources "are instances" of a class. Whether an application checks or infers is left open. | [RDF Schema 1.1](https://www.w3.org/TR/rdf-schema/) |
| OWL 2 | Ontology language with formal meaning. Profiles EL (polynomial time), QL (LogSpace, relational access) and RL (polynomial time, rule engines over RDF). DL is a restriction that maps to SROIQ; Full has no restrictions. | [OWL 2 Overview](https://www.w3.org/TR/owl2-overview/) |
| SHACL | Recommendation of 20 Jul 2017. Validates a data graph against a shapes graph (node and property shapes). The report is RDF, with `sh:conforms` true only when there are no results. | [SHACL](https://www.w3.org/TR/shacl/) |
| SPARQL 1.1 | Recommendation of 21 Mar 2013. Forms SELECT and CONSTRUCT (ASK and DESCRIBE also exist). Property paths `^ / | * + ? !`. Eleven companion Recommendations, including Update, Federated Query, Protocol and Graph Store HTTP. | [SPARQL 1.1 Query](https://www.w3.org/TR/sparql11-query/) |
| JSON-LD 1.1 | Recommendation of 16 Jul 2020: Linked Data in JSON. A context may be given by IRI, so a processor may fetch it. The security section was not in the text I could read. | [JSON-LD 1.1](https://www.w3.org/TR/json-ld11/) |
| SKOS | Recommendation of 18 Aug 2009 for thesauri and taxonomies. Concepts, schemes, `broader`/`narrower` (not transitive by convention), `related`, one `prefLabel` per language. | [SKOS Reference](https://www.w3.org/TR/skos-reference/) |
| Turtle | Recommendation of 25 Feb 2014, UTF-8, `text/turtle`. | [Turtle](https://www.w3.org/TR/turtle/) |
| N-Triples | Line-based subset of Turtle. The 1.2 Working Draft (22 Nov 2026) defines a canonical form: one triple per line, LF endings, uppercase hex, lowercase language tags. | [RDF 1.2 N-Triples](https://www.w3.org/TR/rdf12-n-triples/) |
| N-Quads | Not read for this note. RDFC-1.0 outputs canonical N-Quads, per the next row. | [RDFC-1.0](https://www.w3.org/TR/rdf-canon/) |
| RDFC-1.0 | Recommendation of 21 May 2024. Gives blank nodes deterministic identifiers so datasets can be compared, signed or hashed. SHA-256 default; SHA-384 must be supported. "Poisoned" datasets can run impractically long, so implementations must stop early. | [RDFC-1.0](https://www.w3.org/TR/rdf-canon/) |
| PROV-O | Recommendation of 30 Apr 2013. Entity, Activity, Agent; `wasGeneratedBy`, `used`, `wasDerivedFrom`, `wasAttributedTo`. | [PROV-O](https://www.w3.org/TR/prov-o/) |
| ISO GQL | ISO/IEC 39075:2024, published April 2024, 610 pages. Covers creating, querying, maintaining and controlling property graphs. | [ISO 39075](https://www.iso.org/standard/76120.html) |
| SQL/PGQ | ISO/IEC 9075-16:2023, published June 2023. Defines how SQL represents and interacts with property graphs. | [ISO 9075-16](https://www.iso.org/standard/79473.html) |
| openCypher | Resources: reference, TCK (Cucumber tests), grammar (ISO WG3 BNF in release 2024.2). openCypher 9 was "the last release ... before ... the road to GQL." Neo4j, Inc. copyright; no license text on the page. | [openCypher resources](https://opencypher.org/resources/) |

Inference: Two families need two models. RDF is a set of triples with global IRIs and a standard validation (SHACL), reasoning (OWL) and signing (RDFC) story. Property graphs (GQL, SQL/PGQ, Cypher) are queried, not validated by a shared standard I found. An Oska library should pick RDF as the interchange model and treat property-graph query as a query-language adapter over `std.sql` or a server.

Open question: I did not read the GQL or SQL/PGQ text itself (ISO pages show only abstracts), the SPARQL Update or Protocol specs, or the JSON-LD security section. Any claim about those is not made here.

## 2. Building

### Ingest

- Standards: Turtle and N-Triples are text formats ([Turtle](https://www.w3.org/TR/turtle/), [N-Triples](https://www.w3.org/TR/rdf12-n-triples/)); JSON-LD loads contexts by IRI ([JSON-LD](https://www.w3.org/TR/json-ld11/)).
- Oska today: text and bytes read through a capability are untrusted values, and converting one to a validated type is the only way to a trusted value ([GLOSSARY](../../GLOSSARY.md), "Untrusted value", "Validator").
- Inference: A parser that takes `Untrusted` text and returns a typed `Triple` (with `Iri` as a validated type) is the same shape as `std.json`. Strict N-Triples first: it is line-based, so a limit per line and per file is easy to enforce.
- Inference: Fetching a remote JSON-LD `@context` is a network effect. In Oska it would need a `HostConnect` capability ([GLOSSARY](../../GLOSSARY.md), "Host capability"), so a JSON-LD processor would be offline by default. That removes a known risk class by construction. Whether the JSON-LD spec lists this as a risk I could not confirm.

### Extraction from text with LLMs

- Oska today: `std.llm` takes a `Budget` capability that caps tokens and calls ([GLOSSARY](../../GLOSSARY.md), "Budget"). Untrusted text stays untrusted through text operations. Sink literals keep untrusted text out of structural positions ([GLOSSARY](../../GLOSSARY.md), "Sink literal", "Structural position").
- Inference: Model output built from a document is untrusted data. The safe flow is: LLM returns candidate triples as text, the program parses them with the strict codec, and only IRIs that pass a validator (known namespace, allowed vocabulary) become trusted. Triples that fail go to a review queue, not the graph.
- Inference: Record each extraction as PROV-O: the Activity is the LLM call, the Agent is the model, the Entity used is the source document hash. This is a template of about 40 lines over the vocabulary in [PROV-O](https://www.w3.org/TR/prov-o/).

### Entity resolution

- Standards: SKOS has `exactMatch`/`closeMatch` mapping links ([SKOS](https://www.w3.org/TR/skos-reference/); the section was truncated in my read, so details are not claimed).
- Inference: Resolution should emit candidate match triples with a score and a provenance, not merge nodes. `Map` with insertion order gives deterministic blocking and output ([GLOSSARY](../../GLOSSARY.md), "Insertion order"). Merging is a human or approver step; the `Approval` value is single use and shown with its summary ([GLOSSARY](../../GLOSSARY.md), "Approval").

### Validation and provenance

See sections 3 and 4 for SHACL and RDFC.

## 3. Operating

### Storage and query

- Oska today: `std.sql` with `sql"..."` sink literals, where text is structural and parameters are data ([GLOSSARY](../../GLOSSARY.md), "Sink literal", "Data position"). Per its glossary entry, `Map` has an entry limit.
- Inference: Smallest durable store: a SQLite table of quads `(g, s, p, o)` with indices, written through `std.sql`. SQL/PGQ ([ISO 9075-16](https://www.iso.org/standard/79473.html)) is the standard bridge from SQL to graphs, but I would not target it before the engine supports it; I did not verify any engine does.
- Inference: A SPARQL client over `std.http` (SPARQL Protocol, [SPARQL 1.1 suite](https://www.w3.org/TR/sparql11-query/)) costs far less than an engine: build the query from a sink literal, send with a `HostConnect` to one endpoint. A query string with untrusted text in a structural position would be a compile error, which is the SPARQL-injection answer.

### Reasoning

- Standards: OWL 2 RL is polynomial and aimed at rule engines over RDF triples; EL is polynomial; QL rewrites to relational queries ([OWL 2 Overview](https://www.w3.org/TR/owl2-overview/)). RDFS inference is limited ([RDFS](https://www.w3.org/TR/rdf-schema/)).
- Inference: If anything, implement RDFS subclass/subproperty closure and a few OWL 2 RL rules, run with a step limit (Oska already has one, [ADR 0021](../adr/0021-a-step-limit-stops-at-the-same-step-on-every-backend.md)) so a hostile ontology cannot loop. Full OWL DL is not in scope.

### Versioning, diff, patch, and access control

- Standards: RDFC-1.0 yields canonical N-Quads, so a hash of a graph is stable across serializations ([RDFC-1.0](https://www.w3.org/TR/rdf-canon/)). N-Triples canonical form gives one line per triple ([N-Triples](https://www.w3.org/TR/rdf12-n-triples/)).
- Oska today: Bytes and crypto in `std` (the glossary says TLS, git and crypto are written in Oska, [ADR 0012](../adr/0012-tls-git-and-crypto-are-written-in-oska.md)); the lockfile records content hashes for packages ([GLOSSARY](../../GLOSSARY.md), "Packages"). I did not verify a general content-addressed store or build cache API for user data.
- Inference: Diff of two graphs without blank nodes is a set difference of sorted canonical N-Triples lines: tiny. With blank nodes, canonicalize first and bound the work, because RDFC says poisoned datasets must be aborted. A patch is a list of added and removed triples; a graph version is a hash of its canonical form plus a signed parent hash.
- Inference: Access control maps to capabilities: a `GraphRead` capability attenuated to one named graph, as `DirRead` is attenuated to a directory ([GLOSSARY](../../GLOSSARY.md), "Attenuation"). Classification ([ADR 0029](../adr/0029-classification-is-a-flag-on-text-and-bytes-with-sink-ceilings.md), decided, not built) could tag triples that came from restricted documents so they cannot reach an `std.llm` sink above its ceiling.

## 4. Maintenance

### Constraint validation and schema evolution

- Standards: SHACL validates a data graph against shapes and returns an RDF report ([SHACL](https://www.w3.org/TR/shacl/)). SKOS integrity conditions exist, for example one `prefLabel` per language ([SKOS](https://www.w3.org/TR/skos-reference/)).
- Inference: SHACL-core (class, datatype, cardinality, node kind, pattern, in) is a small subset that covers most checks. Contracts in signatures could state "takes a graph that conforms to shapes S" as a validated type: the validator returns `Conforming<Graph>` and downstream code relies on it, the same way `Email` works.
- Inference: Schema evolution is a diff of two shapes graphs and ontologies, using the same diff tool. A release check could refuse a change that removes a class still used, like the widening gate for authority ([GLOSSARY](../../GLOSSARY.md), "Widening").

### Drift and audit

- Inference: Drift (extraction output changing as the model changes) is measurable: re-run extraction on a fixed corpus with a pinned model, canonicalize, and diff against the last accepted graph. Oska's pinned float results and ordered `Map` ([ADR 0027](../adr/0027-float-results-are-pinned-by-the-spec-on-every-platform.md), [ADR 0028](../adr/0028-a-map-iterates-in-insertion-order-with-a-fixed-unseeded-hash.md)) make the non-model parts of the pipeline reproducible. The model itself is not.
- Inference: Audit is PROV-O plus signed graph hashes plus the audit-site list for trust assertions ([GLOSSARY](../../GLOSSARY.md), "Audit site").

## 5. Ranked additions

All sizes and rankings are Inference.

| # | Addition | Rough size | Why first |
|---|---|---|---|
| 1 | `std.rdf`: `Iri`, `Literal`, `Triple`, `Graph` (ordered set), strict N-Triples and N-Quads reader and writer in canonical form, with limits | 600 to 900 lines | Everything else needs a value type and a safe parser; mirrors `std.json` |
| 2 | `std.rdf.diff`: set diff and patch of canonical triple lines | 150 lines | Needs only #1 |
| 3 | `std.shacl` core subset returning a report as a graph | 800 to 1,200 lines | Turns validation into a typed gate |
| 4 | RDFC-1.0 canonicalization and hash with a work limit, on `Bytes` and SHA-256 | 400 to 600 lines | Signing and versioning; the spec demands the limit |
| 5 | Triple-store on `std.sql` (quads, indices, graph-scoped capability) | 300 lines | Durable operation without an engine |
| 6 | SPARQL client over `std.http` with sink-literal queries and result parsing | 400 lines | Reaches existing stores |
| 7 | PROV-O helper and an `std.llm` extraction template with validator and review queue | 300 lines | Makes LLM extraction auditable |
| 8 | Turtle and JSON-LD readers (offline contexts only) | 1,000+ lines each | Large grammars; do after the rest |
| 9 | RDFS and OWL 2 RL rule subset | 800+ lines | Only on demand |

Language additions, smaller still: none are required. Inference: a validated-type pattern for `Iri` and `Conforming<Graph>` works with what the glossary says exists. A built-in `iri"..."` sink-literal would be convenient but is optional.

## 6. Risks and what not to build now

- Inference: Do not build a full OWL 2 DL or Full reasoner. OWL 2 DL maps to SROIQ, and the overview states profiles exist because they have lower complexity ([OWL 2 Overview](https://www.w3.org/TR/owl2-overview/)). It is a research project, and existing engines do it.
- Inference: Do not build a SPARQL engine or a native graph database yet. Use a client and `std.sql`.
- Inference: Do not target RDF 1.2 triple terms yet. The spec is a draft ([RDF 1.2](https://www.w3.org/TR/rdf12-concepts/)); N-Triples 1.2 is a Working Draft that "may be updated, replaced, or obsoleted" ([N-Triples 1.2](https://www.w3.org/TR/rdf12-n-triples/)). Ship RDF 1.1.
- Inference: Do not implement GQL. It is 610 pages ([ISO](https://www.iso.org/standard/76120.html)). openCypher 9 is no longer the active line ([openCypher](https://opencypher.org/resources/)) and its page gives no license text.
- Risk, canonicalization: poisoned graphs can burn CPU ([RDFC-1.0](https://www.w3.org/TR/rdf-canon/)). Always set a work limit.
- Risk, LLM extraction: a model can invent IRIs and facts. Trust-tracked text does not make a claim true; it only stops the claim from becoming code or a structural query. A validator decides what counts as trusted, and that validator is the weak point.
- Risk, classification is decided but not built ([ADR 0029](../adr/0029-classification-is-a-flag-on-text-and-bytes-with-sink-ceilings.md)), so per-triple classification waits on it.
- Not verified: the state of `std.sql`, `std.http`, and `std.llm` in code. I read only the glossary and ADR titles, so every "Oska today" claim above is from those docs.

## Sources

1. https://www.w3.org/TR/rdf11-concepts/
2. https://www.w3.org/TR/rdf12-concepts/
3. https://www.w3.org/TR/rdf-schema/
4. https://www.w3.org/TR/owl2-overview/
5. https://www.w3.org/TR/shacl/
6. https://www.w3.org/TR/sparql11-query/
7. https://www.w3.org/TR/json-ld11/
8. https://www.w3.org/TR/skos-reference/
9. https://www.w3.org/TR/turtle/
10. https://www.w3.org/TR/rdf12-n-triples/
11. https://www.w3.org/TR/rdf-canon/
12. https://www.w3.org/TR/prov-o/
13. https://www.iso.org/standard/76120.html
14. https://www.iso.org/standard/79473.html
15. https://opencypher.org/resources/
16. [GLOSSARY.md](../../GLOSSARY.md) and the ADR titles in [docs/adr/](../adr/) (repository)

## Update 2026-12-05

Date of access for every web page below: 2026-12-05. This section closes the four gaps the note left open: GQL and SQL/PGQ, N-Quads, JSON-LD security, and the "Oska today" claims. One citation per claim. Lines that start with "Inference:" are my own conclusions. The text above is unchanged.

### U1. ISO GQL and SQL/PGQ

What I could read: the ISO catalogue pages and one site run by GQL proponents. What I could not read: the text of either standard (paywalled), so I say nothing about their grammar, clause lists or conformance rules.

| Fact | Source |
|---|---|
| ISO/IEC 39075:2024 (GQL), edition 1, published 2024-04, 610 pages. Abstract: it defines data structures and basic operations for property graphs, covering creation, access, querying, maintenance and control, and a data management language for defining and modifying property graph structures and collections, meant to make definitions and manipulation portable across GQL implementations. | [ISO 39075](https://www.iso.org/standard/76120.html) |
| Life cycle: stage "International Standard to be revised" (90.92). Corrigendum ISO/IEC 39075:2024/Cor 1:2026 is published. A replacement, ISO/IEC CD 39075, is under development. | [ISO 39075](https://www.iso.org/standard/76120.html) |
| ISO/IEC 9075-16:2023 (SQL/PGQ), edition 1, published 2023-06, 269 pages. Abstract: "ways for the SQL language to represent property graphs and to interact with them." Same life-cycle stage (90.92). | [ISO 9075-16](https://www.iso.org/standard/79473.html) |
| GQL is developed by ISO/IEC JTC1 SC32 WG3, editors named as Stefan Plantikow and Stephen Cannan; published 17 April 2024. The site says graph pattern matching (GPM) in GQL is kept "as identical as possible" to GPM in SQL/PGQ, and has been technically stable since mid-2022. SQL/PGQ adds property graph views over SQL tables and a `GRAPH_TABLE` function for use in a `FROM` clause. GQL adds data modification and DDL for graph types and graphs, in schema-fixed and schema-flexible variants. | [GQL standards site](https://www.gqlstandards.org/) |

Caveat on the last row: that site is hosted on Google Sites and is copyrighted by JCC Consulting, Inc. for an unincorporated association of GQL proponents (per the page itself). It is not an ISO page. I treat it as secondary material from people close to the working group, and I did not find a WG3 page that says the same.

Inference: The shared pattern-matching core means one path-pattern front end could serve both standards, but I cannot size it without the text. The earlier advice stands: do not implement GQL; if graph query is wanted, send SQL/PGQ text to a server, which needs `std.sql` to run first (see U4).

Inference: A GQL graph type (DDL) is the property-graph counterpart of a SHACL shapes graph, but I could not verify that from the abstracts, so I make no claim about how well they map.

### U2. N-Quads

Read in full: [N-Quads](https://www.w3.org/TR/n-quads/), a W3C Recommendation of 25 February 2014 in the RDF 1.1 suite.

- A line-based format for RDF datasets, like N-Triples but with an optional fourth term, the graph label. A statement is subject, predicate, object, optional graph label, and a terminating period. A statement without a label is in the default graph. ([N-Quads](https://www.w3.org/TR/n-quads/))
- Subject: IRI or blank node. Predicate: IRI. Object: IRI, blank node or literal. Graph label: IRI or blank node. ([N-Quads](https://www.w3.org/TR/n-quads/))
- Media type `application/n-quads`, extension `.nq`, always UTF-8. The older `text/x-nquads` was 7-bit US-ASCII. ([N-Quads](https://www.w3.org/TR/n-quads/))
- Whitespace is spaces or tabs. A comment starts with `#` outside an IRI or string and runs to end of line. A document is statements separated by end-of-line markers, with an optional final one. ([N-Quads](https://www.w3.org/TR/n-quads/))
- Blank nodes start with `_:`. Each distinct label in a document is one fresh blank node, so the label's scope is the document. ([N-Quads](https://www.w3.org/TR/n-quads/))
- Escapes: `\uXXXX` and `\UXXXXXXXX` in IRIs and literals, Turtle string escapes in literals. A literal may not hold a raw double quote, line feed or carriage return, and a backslash may appear only as part of an escape. ([N-Quads](https://www.w3.org/TR/n-quads/))
- The spec defines no canonical form. This corrects the note's table, which implied canonical N-Quads comes from N-Quads; it comes from RDFC-1.0 ([RDFC-1.0](https://www.w3.org/TR/rdf-canon/), as the note already cited).
- Security considerations as the spec states them: an application may infer new assertions or dereference IRIs and so inherits the risks of those IRI schemes; data from untrusted sources can mislead; strings rendered from untrusted documents can mislead readers; visually similar IRIs (look-alike characters, combining marks) can be confused. ([N-Quads](https://www.w3.org/TR/n-quads/))
- The fetch tool returned the page with its example blocks empty, so I did not read the grammar's production names or examples.

Inference: A strict reader is small: split on LF, one statement per line, reject raw control characters, UTF-8 only, cap line length and statement count, treat the blank-node label as scoped to one parse call. Because N-Quads has no canonical form of its own, the writer should follow the canonical N-Triples rules the note already cites ([N-Triples 1.2 WD](https://www.w3.org/TR/rdf12-n-triples/)) and add the graph label last; RDFC-1.0 is the hash path.

Inference: The look-alike IRI warning argues for an IRI validator that is stricter than the RFC grammar (for example, optionally refusing mixed scripts or combining marks in a host), since the spec itself flags the risk and leaves the defence to the application.

### U3. JSON-LD 1.1 security and a safe Oska loader

What I could read and what I could not. The fetch tool cut both the JSON-LD 1.1 syntax Recommendation and the API Recommendation before their security sections (the page text is cut at 120,000 characters), so I did not read section 11 "Security Considerations", the privacy section, or Appendix C of [JSON-LD 1.1](https://www.w3.org/TR/json-ld11/). I read what is below instead. The "security considerations" paragraphs come from a W3C working-group mailing-list archive of a proposed `application/ld+json` media type registration, quoted from the editors' draft text; they are not the final Recommendation text, and I did not compare them with it.

Facts, as read:

- A context can be a URL. The syntax spec points to its Appendix C for "using remote contexts", and notes that a remote context may itself reference other contexts and that relative references in it resolve against the referencing location. Inline contexts let documents be processed "even in the absence of a connection to the Web". ([JSON-LD 1.1](https://www.w3.org/TR/json-ld11/), section 3.1)
- `@import` loads an external context and merges it into the containing context definition. ([JSON-LD 1.1](https://www.w3.org/TR/json-ld11/), section 1.7)
- API: a remote context is fetched through a `LoadDocumentCallback`. If it cannot be dereferenced the processor aborts with "loading document failed"; a processor-defined limit on the size of the remote contexts list gives "context overflow" and aborts; a `remote contexts` array detects cyclic inclusion; and `@base` is ignored in remote contexts. ([JSON-LD 1.1 API](https://www.w3.org/TR/json-ld11-api/), sections 4.1.1 and 4.1.2) The API text I read gave no concrete limit value, only "processor defined".
- Registration text: links to remote contexts "are typically followed automatically", so files are transferred "without the explicit request of the user for each one"; third parties that serve contexts "may ... gather usage patterns"; contexts loaded over non-secure connections such as HTTP "run the risk of being altered" so as to change the active context in a way that "could compromise security"; and an application that depends on a remote context for mission-critical use should "vet and cache the remote context before allowing the system to use it". The same text says the serialization should not be passed to `eval()`, and that because short terms can replace long IRIs, documents "may expand" (the sentence is cut in my read; the draft's point is resource exhaustion, which I did not see in full). ([W3C list archive of the registration request](https://lists.w3.org/Archives/Public/public-json-ld-wg/2020Feb/0024.html))

Inference: What a safe Oska loader must do, each item from a risk in the facts above:

1. Offline by default. The loader takes no network capability. Contexts come from a bundle the program author chose (a `Map` from context IRI to content hash and text), so a document naming an unknown context gets "loading document failed" and not a fetch. Source: the "vet and cache" advice and the `LoadDocumentCallback` failure path above.
2. If fetching is allowed, it is one explicit step, outside the loader, through a `HostConnect` confined to one host and port ([GLOSSARY.md](../../GLOSSARY.md), "Host capability"), HTTPS only, with a body size limit, and the result is stored under its hash and then loaded as a bundle entry. This follows the HTTP-alteration risk above.
3. Treat the document and every context as untrusted text ([GLOSSARY.md](../../GLOSSARY.md), "Untrusted value"); parse with `std.json`, which already has a length limit of 8,388,608 bytes and a depth limit of 128 ([crates/oska-check/src/std/json.osk](../../crates/oska-check/src/std/json.osk), `MAX_LENGTH`, `MAX_DEPTH`).
4. Cap context inclusion depth and count, detect cycles with a visited list, and abort with a typed error when a cap is hit, as the API's cycle and overflow rules do. The cap values are my choice, not the spec's.
5. Cap output: total triples and expanded size, because short terms expand to long IRIs. Count steps through the language's step limit ([ADR 0021](../adr/0021-a-step-limit-stops-at-the-same-step-on-every-backend.md)).
6. Never evaluate document content; the loader only parses and expands data. (I did not check whether the language has an `eval`; ADR 0003 covers macros only.) Source for the risk: the registration text above.
7. Output IRIs stay untrusted until an `Iri` validator passes them (the note's section 2). The N-Quads look-alike warning (U2) applies here too.
8. Support processing mode 1.1 only; refuse 1.0 documents. The API allows a `json-ld-1.0` mode ([JSON-LD 1.1 API](https://www.w3.org/TR/json-ld11-api/), sections 2 and 3), but shipping one mode halves the surface. This is a scoping choice.

This confirms the note's earlier idea that an offline-by-default processor removes the remote-fetch risk by construction, and it now has a source for the risk.

### U4. Oska side: the "Oska today" claims checked against the repository

Checked on 2026-12-05 in the working tree (HEAD merge e424be7, dated 2026-12-04). I read the glossary, the ADRs and the headers of the `.osk` sources. I ran no code, so "exists" means a source file is present and its header says what it is, not that I tested it.

| Claim in the note | Verdict | Evidence |
|---|---|---|
| Untrusted text from a capability; a validator is the only way to a trusted value | Confirmed | [GLOSSARY.md](../../GLOSSARY.md), "Untrusted value", "Validator" |
| Sink literals keep untrusted text out of structural positions; `std.sql` uses `sql"..."` | Confirmed, with a limit: `std.sql` is signature-only and "checks but has no runtime yet"; `oskac run` refuses a program that imports it with `E0371` | [GLOSSARY.md](../../GLOSSARY.md), "Sink literal"; [crates/oska-check/src/std/sql.osk](../../crates/oska-check/src/std/sql.osk) lines 1-5 |
| `Budget` caps tokens and calls for `std.llm` | Budget is confirmed. Correction of 2026-12-06: `std.llm` exists as `crates/oska-check/src/std/llm.osk` (merged 2026-12-01, after the tree this update read). It checks but has no runtime, and `oskac run` refuses it with `E0371`. The first reading here, that no module existed, was wrong | [GLOSSARY.md](../../GLOSSARY.md), "Budget"; [crates/oska-check/src/prelude.osk](../../crates/oska-check/src/prelude.osk) lines 625 and 646; directory [crates/oska-check/src/std/](../../crates/oska-check/src/std/) |
| `HostConnect` host capability | Confirmed | [GLOSSARY.md](../../GLOSSARY.md), "Host capability"; [ADR 0025](../adr/0025-network-access-goes-through-host-narrowed-capabilities.md) |
| `std.http` exists | A source file exists (an HTTPS client over `std.tls`, `GET` and `POST`) and its header does not say "no runtime". I did not run it | [crates/oska-check/src/std/http.osk](../../crates/oska-check/src/std/http.osk) lines 1-12 |
| `Map` has insertion order and an entry limit | Confirmed: insertion order, fixed unseeded hash, default limit 4,194,304 entries (`P0044`), flood panic `P0045`. The built layout copies a whole `Bytes` table on each update or remove, so an update is O(table size) | [ADR 0028](../adr/0028-a-map-iterates-in-insertion-order-with-a-fixed-unseeded-hash.md), "Amendment: what was built" |
| Pinned floats | Confirmed: `Float` is IEEE 754 binary64 with pinned results; it is refused as a `Map` key, `Set` item or sorted key | [GLOSSARY.md](../../GLOSSARY.md), "Float"; [ADR 0027](../adr/0027-float-results-are-pinned-by-the-spec-on-every-platform.md); [ADR 0028](../adr/0028-a-map-iterates-in-insertion-order-with-a-fixed-unseeded-hash.md) |
| Classification decided, not built | Still true: the glossary says "Decided in ADR 0029 and not built yet", and the store writes `public` as the classification until it is built. The store record label already has the field | [GLOSSARY.md](../../GLOSSARY.md), "Classification", "Ceiling"; [crates/oska-check/src/std/store.osk](../../crates/oska-check/src/std/store.osk) header; [ADR 0029](../adr/0029-classification-is-a-flag-on-text-and-bytes-with-sink-ceilings.md) |
| TLS, git and crypto written in Oska | Confirmed by ADR and by sources present: `sha2.osk`, `ed25519.osk`, `chacha20poly1305.osk`, `tls.osk` | [ADR 0012](../adr/0012-tls-git-and-crypto-are-written-in-oska.md); [crates/oska-check/src/std/](../../crates/oska-check/src/std/) |
| `std.json` is the model for a parser | Confirmed: `parse(Untrusted<String>) -> Result<Value, Error>`, `encode`, `decode` with a `Schema`, length and depth limits | [crates/oska-check/src/std/json.osk](../../crates/oska-check/src/std/json.osk) lines 36-39, 97-121 |

Not verified: whether `std.http` works end to end against a real server, and the other std modules' test status.

What has changed since 2026-11-27 (the note's date), and what had changed before but the note did not say:

- **Map** is in the prelude, written in Oska ([ADR 0028](../adr/0028-a-map-iterates-in-insertion-order-with-a-fixed-unseeded-hash.md) amendment; [map.osk](../../crates/oska-check/src/std/map.osk), 431 lines).
- **Set and Deque** have an ADR and sources ([ADR 0032](../adr/0032-set-and-deque-are-values-written-in-oska-with-no-literals.md); [set.osk](../../crates/oska-check/src/std/set.osk), 144 lines). `Set` keeps insertion order and is a `Map<T, Bool>`. No literal.
- **SortedMap and SortedSet** have an ADR and source ([ADR 0033](../adr/0033-sortedmap-and-sortedset-are-sorted-lists-with-binary-search-and-a-b-tree-waits.md); [sorted.osk](../../crates/oska-check/src/std/sorted.osk), 314 lines). Sorted lists with binary search: O(log n) `get`, O(n) `put` and `remove` ([GLOSSARY.md](../../GLOSSARY.md), "SortedMap"). A B-tree waits for a measured need. `Ord` is defined for integers, `Bool`, `String`, `Option` and `List`, not `Float` ([GLOSSARY.md](../../GLOSSARY.md), "Ord"; [ADR 0034](../adr/0034-ord-and-ordering-order-every-comparable-type.md)).
- **std.store** is built, not just decided: 1,485 lines, a hash-chained append-only log with per-record sealing (ChaCha20-Poly1305, HKDF), typed queries only, and one writer ([crates/oska-check/src/std/store.osk](../../crates/oska-check/src/std/store.osk); [ADR 0040](../adr/0040-the-store-is-a-native-typed-log-with-labels-on-disk.md); [GLOSSARY.md](../../GLOSSARY.md), "Store"). It has no query text, so it is not a SPARQL or SQL engine.
- **Store follow-ups.** [ADR 0053](../adr/0053-a-store-checkpoint-is-signed-and-kept-outside-the-directory.md) (signed checkpoint against rollback) and [ADR 0056](../adr/0056-history-retention-redaction-and-subject-keys.md) / [ADR 0057](../adr/0057-the-erasure-capability-holds-the-wrapping-key-and-the-keyring-erases-subjects.md) (history capability, retention, redaction, subject erasure) are decided. In the engine source the checkpoint is "a later spec" and checkpoint-protection reports `false` ([store.osk](../../crates/oska-check/src/std/store.osk) lines 37 and 1108-1109), so I count them as not built. The directory has no ADRs numbered 0054, 0055 or 0058, so I could not read those; the ADR index says numbers have gaps ([docs/adr/README.md](../adr/README.md)).
- **Regex** is accepted (2026-11-29) and has a source: linear-time, no backreferences or lookaround, a pattern is a structural position (untrusted pattern text is `E0300`, `regex.escape` makes literal text), and limits are fixed (pattern 4096 bytes, program 10,000 instructions) ([ADR 0044](../adr/0044-regular-expressions-are-linear-time-and-a-pattern-is-a-structural-position.md); [regex.osk](../../crates/oska-check/src/std/regex.osk), 1,704 lines).
- **Classification** has not moved: still decided, not built (table above).

### U5. How this moves the ranked additions

All lines are Inference.

- **#1 `std.rdf`** gets easier. `Set<Triple>` gives a graph with insertion order and dedupe; `SortedSet` gives canonical line order; `Map` gives blank-node label maps. Two constraints from the ADRs: `Float` cannot be a `Set` item or key ([ADR 0032](../adr/0032-set-and-deque-are-values-written-in-oska-with-no-literals.md)), so keep literals as lexical text plus datatype IRI and parse numbers on demand; and a `Map` or `Set` update copies a whole table ([ADR 0028](../adr/0028-a-map-iterates-in-insertion-order-with-a-fixed-unseeded-hash.md) amendment), so load by building a list and calling `Set.of` once, not by adding triple by triple. The 4,194,304-entry default limit is also the largest in-memory graph, unless the program lowers it with `with_max_entries`.
- **#2 diff** is cheaper: with `SortedSet.of(list)` the diff is two sorted walks. Sorted `put` is O(n), so build in bulk.
- **#3 SHACL** gets `std.regex` for `sh:pattern`, but with a conflict: a shapes graph supplies the pattern as data, and a pattern from untrusted text is a compile error ([ADR 0044](../adr/0044-regular-expressions-are-linear-time-and-a-pattern-is-a-structural-position.md)). Either the shapes graph must be a trusted input (loaded from the program's own bundle), or `sh:pattern` is limited to patterns that `regex.escape` builds. Decide this before writing the validator.
- **#4 RDFC-1.0** is unchanged in size; it now has `sha2.osk` to build on and `SortedMap` for ordering, but the work limit is still required.
- **#5 triple store on `std.sql`** drops in rank. `std.sql` has no runtime today (`E0371`), so it cannot be a store yet. `std.store` is built and gives sealed, hash-chained, labelled records with typed queries. A quad index would be a record type in `std.store` plus in-memory `SortedMap` indexes. This also gives tamper evidence and a path to the 0053 and 0056 features once they are built.
- **#6 SPARQL client** stays. `std.http` has a source file; I did not verify it end to end.
- **#7 PROV-O and LLM extraction** is blocked on `std.llm` having a runtime. The module exists (see the correction in U4) and has no runtime, like `std.sql`. The PROV-O helper alone is still buildable.
- **#8 Turtle and JSON-LD** keep their rank. U3 turns the "offline contexts only" idea into a requirement list. `std.regex` helps the Turtle tokenizer, though a hand-written scanner is likely safer for IRIs.
- **#9 RDFS and OWL RL** unchanged; `Set` and the step limit help a closure loop.
- **Classification** stays a risk. Per-triple labels need ADR 0029 built. `std.store` already carries a label per record, so triples stored there could take the classification when it lands.

### U6. Revised "what to build first"

1. `std.rdf` core: `Iri` validator (with the look-alike checks of U2), `Literal` (lexical form plus datatype, no `Float`), `Triple`, `Graph` over `Set`, and a strict N-Triples and N-Quads reader and writer in canonical form, with line, statement and file limits.
2. `std.rdf.diff` over sorted canonical lines.
3. RDFC-1.0 hash with a work limit, then signed graph hashes (`ed25519.osk`, `sha2.osk`).
4. SHACL-core, after deciding how `sh:pattern` meets ADR 0044.
5. Quad store on `std.store` with in-memory sorted indexes; revisit `std.sql` after it has a runtime.
6. Offline-only JSON-LD loader with the eight rules of U3; SPARQL client; PROV-O helper.
7. `std.llm` extraction template, after `std.llm` has a runtime. Per-triple classification, after ADR 0029 is built.
8. Not now: GQL, a SPARQL engine, OWL DL, RDF 1.2 triple terms.

### Sources for this update (accessed 2026-12-05)

1. https://www.iso.org/standard/76120.html (ISO/IEC 39075:2024)
2. https://www.iso.org/standard/79473.html (ISO/IEC 9075-16:2023)
3. https://www.gqlstandards.org/ (GQL proponents' site, not ISO; see caveat in U1)
4. https://www.w3.org/TR/n-quads/
5. https://www.w3.org/TR/json-ld11/ (partly read; section 11 and Appendix C not reached)
6. https://www.w3.org/TR/json-ld11-api/ (partly read; security section not reached)
7. https://lists.w3.org/Archives/Public/public-json-ld-wg/2020Feb/0024.html (W3C WG list archive, proposed media type registration)
8. Repository, read 2026-12-05: [GLOSSARY.md](../../GLOSSARY.md); [docs/adr/](../adr/) 0012, 0021, 0025, 0027, 0028, 0029, 0032, 0033, 0034, 0040, 0044, 0053, 0056, 0057; [crates/oska-check/src/std/](../../crates/oska-check/src/std/) `store.osk`, `json.osk`, `sql.osk`, `http.osk`, `regex.osk`, `map.osk`, `set.osk`, `sorted.osk`; [crates/oska-check/src/prelude.osk](../../crates/oska-check/src/prelude.osk)

Prompt-injection check: none of the web pages above contained instructions aimed at an agent.

## Grill 2026-12-06: decisions for the first spec

Adam answered eight questions in a grilling session. These are decisions, not findings, and they come from him. Lines that start with "Inference:" are mine.

1. **Scope.** The first spec is `std.rdf` (codec) plus SHACL-core: class, datatype, cardinality, node kind, `in` and `sh:pattern`. Diff and RDFC-1.0 hashing are later specs.
2. **`sh:pattern` and ADR 0044.** Adam chose to amend [ADR 0044](../adr/0044-regular-expressions-are-linear-time-and-a-pattern-is-a-structural-position.md) and not to leave the constraint out. The amendment is written in that ADR.
3. **How narrow.** The exception is internal: a `pub(pkg)` function in `regex.osk` that only `std.shacl` calls. The public `compile` is unchanged.
4. **Graph type.** `Graph` is a `Set<Triple>`. `Dataset` is a default `Graph` plus a `Map` of named graphs. N-Triples reads a `Graph`; N-Quads reads a `Dataset`. Inference: each graph is its own table, so one update copies one graph (ADR 0028 amendment). Nothing here is measured, so the first ticket is a benchmark on 100,000 triples.
5. **Literals.** A `Literal` keeps its lexical form, datatype `Iri` and language tag. Numbers parse on demand. Equality follows [RDF 1.1 Concepts](https://www.w3.org/TR/rdf11-concepts/).
6. **`Iri`.** Strict RFC 3987, absolute only, 2,048-byte cap, and it refuses look-alikes.
7. **Look-alike data.** Generated from Unicode UTS #39 and pinned. This is [ADR 0068](../adr/0068-look-alike-checks-use-unicode-security-data-generated-from-uts-39-and-pinned.md).
8. **Reader.** It collects up to 20 errors (code, line, column) and never returns a partial graph. Fixed limits: 8,388,608 bytes per file, 65,536 per line, and 4,194,304 triples per graph (the `Map` default), plus a dataset-wide cap that the spec must set. Inference: the file and line limits copy `std.json` and are not measured against real data.

**Open before the spec is written.**
- Read UTS #39 and check the licence of its data files. I know the standard from memory and have not read it for this note.
- Check how SHACL's `sh:pattern` syntax differs from this grammar. From memory, not checked here, SHACL points to the XPath `fn:matches` syntax, which has features this grammar refuses. The spec states the supported subset.
- Reserve error codes for the reader and validator, and check main late for panic and `E` code collisions.
