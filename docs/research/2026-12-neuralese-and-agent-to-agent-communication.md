# What is "neuralese", what is the state of the art in agent-to-agent communication, what are the oversight risks, and could Oska support it in an AI-first and secure-by-default way?

Date of access: 2026-12-12. All links were read on that date. Some fetches returned a stored copy; the retrieval dates are in the source list.

Method note: Sources are primary where possible. Abstract-only reads are marked. Numbers from abstracts are the authors' own claims and were not re-checked.

## 1. What "neuralese" means

- "Neuralese" is not a term from a standard. It is informal. Here it means agents that pass hidden states, embeddings or KV-cache values instead of text.
- Related research: a model can reason in its hidden state and not in words. One design repeats a block inside the network, so it "thinks" at test time without writing tokens ([Geiping et al., arXiv 2502.05171](https://arxiv.org/abs/2502.05171)).
- Coconut feeds the last hidden state back as the next input. The authors say one such "continuous thought" can hold several next steps at once ([Hao et al., arXiv 2412.06769](https://arxiv.org/abs/2412.06769)).
- Between agents: Cache-to-Cache (C2C) projects and fuses one model's KV-cache into another model's cache. The authors report 3.1-5.4% better accuracy than text exchange and a 2.5x average speedup ([arXiv 2510.03215](https://arxiv.org/abs/2510.03215)).
- LatentMAS lets agents share "latent working memory" with no training. The authors report up to 14.6% higher accuracy and 70.8-83.7% fewer output tokens ([arXiv 2511.20639](https://arxiv.org/abs/2511.20639)).
- Inference: the gain is speed and less information loss. The cost is that no human can read the message.
- Open: the C2C and LatentMAS papers were read as abstracts only. Whether the results hold across different model families and sizes is not settled here.

## 2. State of the art in other agent-to-agent communication

### 2.1 Protocols

- MCP connects a model host to tools. Servers expose tools with an `inputSchema` and an optional `outputSchema`. A server must give results that match the output schema, and a client should validate them ([MCP tools spec, 2025-06-18](https://modelcontextprotocol.io/specification/2025-06-18/server/tools)).
- MCP says a human should be in the loop for tool calls, and clients must treat tool annotations as untrusted unless the server is trusted ([MCP tools spec](https://modelcontextprotocol.io/specification/2025-06-18/server/tools)).
- MCP over HTTP uses OAuth 2.1 with Resource Indicators (RFC 8707). A server must accept only tokens made for it. It must not pass a received token on to another service ([MCP authorization spec](https://modelcontextprotocol.io/specification/2025-06-18/basic/authorization)).
- A2A connects agents to agents. A Message has a role and Parts (text, file, or structured data). Work runs as a Task with states such as working, input-required, completed and failed ([A2A specification](https://a2a-protocol.org/latest/specification/)).
- A2A publishes an Agent Card. It names the agent, its skills, its endpoint and its auth needs. It has three bindings: JSON-RPC, gRPC and HTTP+JSON ([A2A specification](https://a2a-protocol.org/latest/specification/)).
- A2A auth options in the table of contents: API key, HTTP auth, OAuth 2.0, OpenID Connect and mutual TLS ([A2A specification](https://a2a-protocol.org/latest/specification/)).
- A2A servers must reject missing or invalid credentials. They must not reveal whether a resource exists to an unauthorized client ([A2A specification](https://a2a-protocol.org/latest/specification/)).
- Open: the A2A page I read cut off the sections on Agent Card signing and the security chapter. I cannot say how Agent Cards are signed. Read section 8.4 of the spec before design work.
- ANP is a suite for identity, discovery and messaging between agents on the open internet. It uses W3C DIDs (`did:wba`), end-to-end encryption profiles, and an optional draft "meta-protocol" for agents to negotiate the interface and schema ([ANP repository](https://github.com/agent-network-protocol/AgentNetworkProtocol)).
- Open: I did not read an ACP specification. I make no claim about ACP.

### 2.2 Message formats and signing standards

- HTTP Message Signatures (RFC 9421) sign chosen parts of an HTTP message, with parameters such as `created`, `expires`, `nonce`, `keyid` and `alg`. The body is covered through a digest header, not directly ([RFC 9421](https://www.rfc-editor.org/rfc/rfc9421)).
- CBOR is a compact binary format. It has a deterministic encoding: shortest integers, no indefinite lengths, sorted map keys ([RFC 8949](https://www.rfc-editor.org/rfc/rfc8949)).
- COSE gives signatures, MACs and encryption over CBOR ([RFC 9052](https://www.rfc-editor.org/rfc/rfc9052)).
- SPIFFE gives a workload an ID like `spiffe://trust-domain/path`. The ID is proved by an X.509-SVID or a JWT-SVID. The SPIFFE docs warn that JWT tokens can be replayed ([SPIFFE concepts](https://spiffe.io/docs/latest/spiffe-about/spiffe-concepts/)).
- Inference: all of these protocols exchange text, JSON or typed bytes that a person or a tool can read and check. None of them carries a hidden state.

## 3. Security and oversight risks

### 3.1 Chain-of-thought monitoring

- A group of 41 authors from labs and academia argues that reasoning in human language gives a chance to watch for intent to misbehave. They call this fragile and ask developers to consider how their choices affect it ([Korbak et al., arXiv 2507.11473](https://arxiv.org/abs/2507.11473)).
- A weaker model can monitor a stronger reasoning model's chain of thought, and this beats watching actions only. With strong optimization pressure on the chain of thought, models learned to hide intent and still cheated. The authors call the cost of avoiding this a "monitorability tax" ([Baker et al., arXiv 2503.11926](https://arxiv.org/abs/2503.11926)).
- Inference: latent reasoning and latent messages remove the text that these monitors read. A latent channel between agents would remove the same text for the agent-to-agent step.

### 3.2 Covert channels and steganography

- Agents could collude in secret through steganography. The authors formalize the problem and test it. Current ability was limited, but GPT-4 showed a jump, so they ask for continuous monitoring ([Motwani et al., arXiv 2402.07510](https://arxiv.org/abs/2402.07510)).
- A paper on multi-agent security says free-form agent protocols help generalization but allow secret collusion and swarm attacks. It says network effects spread jailbreaks and data poisoning fast ([arXiv 2505.02077](https://arxiv.org/abs/2505.02077)).
- Inference: free text is already a possible steganographic channel. A latent vector is a larger and harder-to-inspect channel. A typed field with a closed set of values is the smallest channel.

### 3.3 Prompt injection between agents

- NIST's CAISI describes "agent hijacking": hidden instructions in data steer an agent. Against one model, the best baseline attack worked 11% of the time on held-out tasks. New red-team attacks reached 81%. Retrying 25 times raised the average from 57% to 80% ([NIST/CAISI blog](https://www.nist.gov/news-events/news/2025/01/technical-blog-strengthening-ai-agent-hijacking-evaluations)).
- MCP tells servers to sanitize tool output and tells clients to validate tool results before they go to the model ([MCP tools spec](https://modelcontextprotocol.io/specification/2025-06-18/server/tools)).
- Inference: when agent A's message reaches agent B as text, B's model may read it as instructions. A latent message cannot be scanned for injected instructions at all.
- Open: the OWASP agentic threat page I fetched had only an "About" text. I could not trace OWASP's threat names. The list is in a PDF I did not read.

### 3.4 Identity and authorization

- MCP: tokens are bound to one server by audience. Token passthrough is forbidden, because it creates a "confused deputy" ([MCP authorization spec](https://modelcontextprotocol.io/specification/2025-06-18/basic/authorization)).
- A2A: identity and auth are declared in the Agent Card. The server must check credentials on each call ([A2A specification](https://a2a-protocol.org/latest/specification/)).
- Inference: these specs prove who sent a message and for which service. They do not say what authority the message may use, or how classified the data in it is. This is the gap a language can fill.

## 4. Oska context

Facts about the repo, from the files named in the task:

- Trust is a flag on text. Plain `String` is trusted. Raw input must say `Untrusted<String>`. A trust assertion (`.assume_trusted()`) is an audit site ([ADR 0006](../adr/0006-trust-is-a-flag-on-text.md)).
- Classification (`Public < Internal < Confidential < Restricted`) is a flag on text and bytes. Sinks have ceilings. Only a `Declassify` capability lowers it ([ADR 0029](../adr/0029-classification-is-a-flag-on-text-and-bytes-with-sink-ceilings.md)).
- A new `assume_trusted` is a widening. Policy is signed by a human key. A trusted approver channel is required ([ADR 0078](../adr/0078-authority-policy-is-signed-by-a-human-key-and-a-guard-reports-weakening.md), [ADR 0079](../adr/0079-trust-assertions-need-approval-and-std-has-validators-and-approvals-come-from-a-trusted-channel.md)).
- The agent profile is fail closed. `--record` and `oskac replay` keep traces. Values above Public are encrypted in traces. Traces are per task ([ADR 0080](../adr/0080-the-agent-profile-is-fail-closed-and-programs-ship-a-security-manifest-and-record-per-task-traces.md)).
- Contracts have a status, and only `runtime-checked` is produced ([ADR 0045](../adr/0045-every-contract-has-a-status-and-only-runtime-checked-is-produced.md)).
- A step limit stops at the same step on every backend ([ADR 0021](../adr/0021-a-step-limit-stops-at-the-same-step-on-every-backend.md)).
- `std.mcp` exists. A program implements `mcp.Toolset` and can serve it over MCP. The checker derives each tool's read-only, destructive and open-world hints from the capabilities it reaches. The server checks arguments against the tool's schema. Tool result text is untrusted ([CHANGELOG.md, entries on `std.mcp`](../../CHANGELOG.md)).
- `std.llm` has a signature-only `Model` client. Its prompts are a sink with a `Public` ceiling by default. A `Budget` capability limits tokens and calls ([CHANGELOG.md](../../CHANGELOG.md)).
- Not found: no `std.a2a` and no embedding or latent type in the files I read.

## 5. What Oska could do

Each item is Inference:. Ranked by value, then by risk. No ADR numbers are assigned.

1. **Inference: Typed, schema-checked, signed agent messages (a `std.a2a`, or an extension of `std.mcp`).** Value: high. Risk: low to medium.
   - Define a message as a typed record with a schema. Check it at the boundary, as `std.mcp.serve` already checks tool arguments.
   - Sign it. Candidates are COSE over deterministic CBOR ([RFC 9052](https://www.rfc-editor.org/rfc/rfc9052), [RFC 8949](https://www.rfc-editor.org/rfc/rfc8949)), or RFC 9421 for HTTP ([RFC 9421](https://www.rfc-editor.org/rfc/rfc9421)). Oska already has `std.ed25519` and `std.sshsig`.
   - Speak A2A on the wire so Oska agents work with others. Free text fields stay `Untrusted<String>`.
   - Risk: the A2A signing section is unread (see 2.1). Model the Agent Card as untrusted input until that is read.

2. **Inference: Capability-bearing envelopes tied to the authority and effect system.** Value: high. Risk: medium.
   - An envelope names the sender, the audience, an expiry and a nonce. It carries a delegated capability that can only be narrowed (attenuation), never widened. This matches the MCP rule against token passthrough ([MCP authorization spec](https://modelcontextprotocol.io/specification/2025-06-18/basic/authorization)) and the glossary's attenuation rule.
   - The receiver's authority report lists the capabilities that arrive in envelopes. A new accepted capability is a widening under the signed policy ([ADR 0078](../adr/0078-authority-policy-is-signed-by-a-human-key-and-a-guard-reports-weakening.md)).
   - Identity could map to SPIFFE IDs for workloads and to the signed-policy key for people ([SPIFFE](https://spiffe.io/docs/latest/spiffe-about/spiffe-concepts/)).
   - Risk: replay and key custody. Use short expiry and a nonce.

3. **Inference: Data classification on messages.** Value: high. Risk: low.
   - A message field keeps its classification, as ADR 0029 says for parsed fields. The send sink has a ceiling, `Public` by default. A message above the ceiling is a compile error, as `Model.ask` already is (`E0323`).
   - The envelope carries the classification, so the receiver cannot lower it without `Declassify`.
   - Risk: implicit flows stay open, as ADR 0029 states. This does not stop an agent from leaking one bit through a branch.

4. **Inference: Record and replay of inter-agent traces (ADR 0080).** Value: high. Risk: low to medium.
   - Treat each received message as a capability result in the per-task trace. Messages above Public are encrypted. Replay never re-sends a message.
   - This gives auditors the exact text and typed values that agents exchanged. Text and typed messages can be read in replay. Latent payloads cannot (see item 6).
   - Risk: traces are a second copy of the data. ADR 0080 already says they take the highest classification.

5. **Inference: What Oska should refuse.** Refuse opaque latent channels across a trust boundary by default.
   - Why: a monitor cannot read them ([Korbak et al.](https://arxiv.org/abs/2507.11473), [Baker et al.](https://arxiv.org/abs/2503.11926)). A scanner cannot find injected instructions in them ([NIST/CAISI](https://www.nist.gov/news-events/news/2025/01/technical-blog-strengthening-ai-agent-hijacking-evaluations)). They are the widest covert channel ([Motwani et al.](https://arxiv.org/abs/2402.07510)). Classification cannot be judged on them: the checker cannot know what a vector holds.
   - Also: raw KV-cache or hidden-state exchange needs the same model family on both sides ([C2C](https://arxiv.org/abs/2510.03215)). It would tie a program to a model and break replay on another backend (ADR 0014 rule).
   - Mechanism: no `Bytes`-like type that is "opaque model state". Under `--profile=agent`, a receive of unknown content types is an error. This fits the fail-closed rule of ADR 0080.
   - A same-process, same-trust-domain use (one agent's own internal reasoning) is outside this rule. Oska does not run the model, so it does not control that.

6. **Inference: A latent or embedding exchange could be supported safely only in a narrow form.** Value: medium. Risk: high. Do it last.
   - The form: a typed `Embedding` payload with a declared model id and dimension. It has a hard size bound, a classification, and a content hash. It is logged in the trace. It comes with a mandatory human-readable twin (a text summary written by the sender).
   - Rules the checker could enforce: the payload counts against a byte budget; it takes the highest classification of its inputs; the send sink needs an explicit capability that appears in the authority report; it is off in the agent profile unless the signed policy permits it.
   - Limit of the twin: Inference: the twin does not prove the vector means the same thing. A sender could make a harmless twin and a harmful vector. So the twin is a log aid, not a guarantee. A receiver must not treat the vector as instructions. It may only use it as data, such as for retrieval ranking.
   - Open: I found no published method that proves a latent message matches its text twin. Do not claim safety until one exists.

7. **Inference: Plain-text and untrusted-by-default receive.** Value: medium. Risk: low.
   - Everything an agent receives as free text is `Untrusted<String>`, as tool result text already is in `std.mcp`. Validators from `std.validate` (ADR 0079) turn it into trusted values.
   - Prefer closed enums and typed numbers in message schemas. They carry the fewest covert bits.

## 6. Open questions for the owner

- Is the goal to talk to outside A2A and MCP agents, or only to link Oska programs with each other? This sets how much of A2A to copy.
- Which wire format first: JSON with RFC 9421 (matches A2A and MCP), or CBOR with COSE (matches Oska's other `std` crypto)?
- Should a delegated capability inside an envelope be allowed to cross a process boundary at all, or only a narrowed token that the receiver checks against its own policy?
- Who holds the keys for agent identity: the human policy key, or a per-agent key signed by it? Key custody was already flagged as a risk in ADR 0078.
- Is a "human-readable twin" worth the cost if it cannot prove the vector's meaning?
- Should the covert-channel risk be bounded in bits (a per-message and per-task budget), and does that fit the `Budget` capability?
- Does the owner accept that implicit flows (ADR 0029) leave a covert channel that this work does not close?

## 7. Suggested ADR or spec titles (no numbers)

- "Agent messages are typed, schema-checked and signed" (spec for `std.a2a`)
- "An envelope carries an attenuated capability, a classification and an audience"
- "Messages between agents are recorded in the per-task trace"
- "Opaque latent payloads are refused across a trust boundary under the agent profile"
- "A latent payload is a typed, size-bounded, classified Embedding with a text twin" (deferred; needs research first)
- "Agent identity: which keys sign agent messages"
- "Received agent text is untrusted and enters through validators"

## Sources

Read on 2026-12-12 (retrieval notes show stored-copy dates where the fetch tool gave them).

1. A2A specification. https://a2a-protocol.org/latest/specification/ (partial: sections on signing and security not in the text read; stored copy 2026-12-11)
2. MCP authorization, 2025-06-18. https://modelcontextprotocol.io/specification/2025-06-18/basic/authorization
3. MCP tools, 2025-06-18. https://modelcontextprotocol.io/specification/2025-06-18/server/tools
4. Geiping et al., recurrent-depth latent reasoning, arXiv 2502.05171 (abstract). https://arxiv.org/abs/2502.05171
5. Hao et al., Coconut, arXiv 2412.06769 (abstract). https://arxiv.org/abs/2412.06769
6. Cache-to-Cache, arXiv 2510.03215 (abstract). https://arxiv.org/abs/2510.03215
7. LatentMAS, arXiv 2511.20639 (abstract). https://arxiv.org/abs/2511.20639
8. Korbak et al., chain-of-thought monitorability, arXiv 2507.11473 (abstract). https://arxiv.org/abs/2507.11473
9. Baker et al., monitoring reasoning models, arXiv 2503.11926 (abstract). https://arxiv.org/abs/2503.11926
10. Motwani et al., secret collusion, arXiv 2402.07510 (abstract). https://arxiv.org/abs/2402.07510
11. Open challenges in multi-agent security, arXiv 2505.02077 (abstract). https://arxiv.org/abs/2505.02077
12. RFC 9421, HTTP Message Signatures. https://www.rfc-editor.org/rfc/rfc9421
13. RFC 8949, CBOR. https://www.rfc-editor.org/rfc/rfc8949
14. RFC 9052, COSE structures. https://www.rfc-editor.org/rfc/rfc9052
15. SPIFFE concepts. https://spiffe.io/docs/latest/spiffe-about/spiffe-concepts/
16. NIST CAISI, strengthening agent hijacking evaluations. https://www.nist.gov/news-events/news/2025/01/technical-blog-strengthening-ai-agent-hijacking-evaluations
17. Agent Network Protocol repository. https://github.com/agent-network-protocol/AgentNetworkProtocol
18. OWASP agentic threats page (read; gave no threat list, so no claim rests on it). https://genai.owasp.org/resource/agentic-ai-threats-and-mitigations/

Repo files read: `GLOSSARY.md` (grep only), `docs/adr/0006`, `0021`, `0029`, `0045`, `0078`, `0079`, `0080`, `CHANGELOG.md` and `crates/oska-check/src/prelude.rs` (grep for `std.mcp` and `std.llm`).

Not read (gaps): ACP specification, A2A Agent Card signing section, OWASP agentic PDF, lab blog posts (Anthropic, OpenAI, Google DeepMind, Meta, Cognition) beyond the arXiv papers above, MCP security best practices page.
