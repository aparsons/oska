# Certificates from an ACME CA: std.acme

`std.acme` is an ACME client (RFC 8555) written in Oska. A program that needs a certificate for its own name asks a certificate authority (CA) for one, keeps it on disk, and asks again when it is due. The CA is configuration: you pass its directory URL and, when it wants one, External Account Binding credentials. Nothing about a CA is built in ([ADR 0036](../adr/0036-acme-is-a-standard-library-client-and-the-certificate-authority-is-configuration.md)). The design is in spec [#824](https://github.com/aparsons/oska/issues/824) and the [research note](../research/2026-11-lets-encrypt-acme.md). Every program on this page is checked by `oskac` when the documentation is tested.

**The crypto is hand-written and has not been audited.** `std.acme`, `std.jws`, `std.base64url`, `std.x509_csr` and the signing in `std.ecdsa` are Oska code, like the rest of the TLS and crypto stack ([ADR 0012](../adr/0012-tls-git-and-crypto-are-written-in-oska.md)). They are held by RFC test vectors and recorded CA transcripts, not by an outside review. Do not rely on them where a mistake would be costly until they have been reviewed.

## What waits on the web services spec

`std.acme` is the client half only. These wait on the web services spec ([#826](https://github.com/aparsons/oska/issues/826)), which owns a public listener, an HTTP/1.1 server and a TLS 1.3 server:

- **HTTP-01 on a public port 80.** Oska cannot listen on a public port yet (listening is loopback-only, [ADR 0025](../adr/0025-network-access-goes-through-host-narrowed-capabilities.md)). The library gives your `Responder` the path and the body of the proof; serving them to the CA is your job, with a web server of your own.
- **TLS-ALPN-01.** It needs a TLS server that answers `acme-tls/1`. `ChallengeKind.TlsAlpn01` is parsed, and `issue` does not answer it.
- **Certificate reload.** A running Oska server cannot yet swap in a renewed certificate. `std.acme` writes the new chain and key, and the program that serves them has to be restarted or reload them itself.
- **`oska serve --acme`** is deferred for the same reason. If it comes, it is a thin wrapper over `std.acme`.

DNS-01 needs none of these: your `Responder` sets a TXT record by whatever means you have.

## Issue and keep a certificate for one name

The program below gets a certificate for `example.com` and `www.example.com`, or keeps the one it stored. It uses HTTP-01: the `Responder` writes the proof into a directory that your own web server serves at `/.well-known/acme-challenge/<token>` on port 80 of the name. The CA here is Let's Encrypt's staging directory; swap the URL (and the host in `net.restrict_to`) for another CA.

```oska
use std.acme
use std.tls

// The caller's own web server serves the files in this directory at
// /.well-known/acme-challenge/<token> on port 80 of the name.
cap struct Webroot { dir: DirWrite }

impl acme.Responder for Webroot {
    fn present(self, proof: acme.Proof) -> Result<(), String> {
        let file = self.dir.restrict_to_file(Path.new(proof.token))
        match file.write(proof.key_authorization) {
            Ok(_) => Ok(())
            Err(_) => Err("could not write the proof")
        }
    }

    fn cleanup(self, proof: acme.Proof) -> () {}
}

// The library has no clock to sleep on, so the caller says how to wait.
cap struct Nap { clock: Clock }

impl acme.Waiter for Nap {
    fn wait(self, seconds: Int) -> () {
        let until = self.clock.now_millis() + seconds * 1000
        while self.clock.now_millis() < until {
        }
    }
}

const DIRECTORY: String = "https://acme-staging-v02.api.letsencrypt.org/directory"

fn certificate(
    domain: AcmeDomain,
    host: HostConnect,
    state: Dir,
    webroot: DirWrite,
    random: Random,
    clock: Clock,
    names: List<String>,
) -> Result<String, Untrusted<String>> {
    let store = acme.Store.new(state.read_only(), state.write_only())
    let now = clock.now_millis() / 1000
    match store.load_certificate("site", names, now, 30 * acme.DAY) {
        Ok(Some(issued)) => { return Ok("kept the stored certificate") }
        Ok(None) => {}
        Err(error) => { return Err("{error}") }
    }
    let transport = acme.HttpsTransport.new(host, tls.TlsConfig.default(), random, clock)
    let directory = match acme.fetch_directory(transport, DIRECTORY, false) {
        Ok(d) => d
        Err(error) => { return Err("{error}") }
    }
    var client = match store.open_client(transport, directory, random, ["mailto:admin@example.com"], true, false) {
        Ok(c) => c
        Err(error) => { return Err("{error}") }
    }
    let issued = match client.issue_within(domain, transport, Webroot(dir: webroot), Nap(clock: clock), random, names, acme.ChallengeKind.Http01, 30) {
        Ok(i) => i
        Err(error) => { return Err("{error}") }
    }
    match store.save_certificate("site", issued) {
        Ok(_) => Ok("issued a certificate")
        Err(error) => Err("{error}")
    }
}

fn main(io: Stdout, net: Net, fs: Fs, random: Random, clock: Clock, grant: Acme, args: Args) -> Result<(), IoError> {
    if !args.get(1).is_some() {
        return io.println("pass any argument to contact the CA")
    }
    let domain = grant.restrict_to("example.com")
    let host = net.restrict_to("acme-staging-v02.api.letsencrypt.org", 443)
    let state = fs.restrict_to("acme-state")
    let webroot = fs.restrict_to("webroot").write_only()
    match certificate(domain, host, state, webroot, random, clock, ["example.com", "www.example.com"]) {
        Ok(message) => io.println(message)
        Err(message) => io.println("failed: {message}")
    }
}
```

Reading it from the top:

- **`Acme` and `AcmeDomain`.** `main` declares `Acme`, which grants nothing by itself. `grant.restrict_to("example.com")` gives an `AcmeDomain` that permits `example.com` and the names beneath it. `client.issue_within(domain, ...)` orders only names it permits; any other name stops with `P0006` before a request is made. Only `issue_within` (and `require_names`) enforces an `AcmeDomain`: plain `issue`, `new_order` and `renew` take none, so use `issue_within` when the narrowing must bind. `oskac check` lists the narrowing, so a reviewer sees which names the program may certify. `acme.permits(domain, name)` asks without stopping.
- **The CA is one host.** `net.restrict_to(host, 443)` gives the `HostConnect` for the CA. `acme.HttpsTransport.new(host, tls_config, random, clock)` sends only to that host and port and refuses any URL that names another (`ForeignHost`), so a CA cannot send the client elsewhere. A directory URL that is not `https` is refused (`InsecureUrl`), except a loopback address when you pass `allow_loopback: true`, for a test CA.
- **Storage.** `acme.Store.new(read, write)` takes a `DirRead` and a `DirWrite` of one directory, which must exist, and touches nothing outside it. It keeps `account.key`, `account.url`, `cert-<label>.key` and `cert-<label>.pem`. Both key files are written with mode 0o600 on Linux and macOS, and a key file that already exists readable by its group or others is refused. On Windows a file keeps the access list it inherits, so give the store a directory only your user can read. `open_client` reuses a stored account (no request) or makes one and keeps its URL, so a restart asks the CA for neither the account nor, while it is not due, the certificate. `load_certificate(label, names, now, renew_before)` gives `None` when there is none, it lacks a name, or it expires within `renew_before` seconds. A label is 1 to 64 letters, digits, `_` or `-`.
- **Keys are `Secret` values.** The account key and the certificate key are never printed, interpolated, logged or compared, and `std.acme` calls `expose()` only to write a key file. `issued.key` is a `Secret<Bytes>`; if you use it to serve TLS, that `expose()` is an audit site in your program.
- **CA text is untrusted.** Every URL, token and status the CA sends is validated before use. A problem document's `detail` stays `Untrusted<String>`, which is why the error text in the program is `Untrusted<String>`: show it to a person, never use it as a name, a path or a command.
- **`Responder` and `Waiter`.** `present` is called before the CA is told to check, and `cleanup` after the authorization is decided, pass or fail. `Proof` holds the exact values: `path` and `key_authorization` for HTTP-01, `txt_name` and `txt_value` for DNS-01. The library has no clock to sleep on, so `Waiter.wait(seconds)` is yours; the one above spins on the clock, and a real program would sleep in whatever way its host offers. The last argument of `issue_within` is the most polls of each wait.
- **A wildcard** needs `ChallengeKind.Dns01` (RFC 8555 section 7.1.3); `issue` refuses `*.example.com` with HTTP-01 before it orders.

## Renewal

Certificates are getting shorter (200 days from 2026-03-15, 100 from 2027-03-15, 47 from 2029-03-15), so a program renews its own. The library decides when and leaves the loop to you, because it has no clock of its own:

- `client.plan(transport, certificate, random)` asks the CA for its ARI renewal window (RFC 9773) and returns a `Planned`: a `RenewalPlan` with `renew_at` (seconds since 1970) and its `source`, `PlanSource.Window` or `PlanSource.Backstop`, and the CA's `retry_after`. With no usable window the plan is the backstop, one third of the lifetime before expiry, or one half for a certificate valid under 10 days (`acme.SHORT_LIFETIME`). `renewal_info` and `ari_url` are the pieces.
- `acme.next_check(retry_after, now)` says when to ask the CA again, at least `acme.MIN_CHECK` and at most a day away, and `acme.DEFAULT_CHECK` (six hours) when the CA said nothing.
- `acme.failure_wait(error)` and `acme.may_attempt(plan, last_failure, wait, now)` keep a failed renewal to one try a day, longer when the CA rate-limited you.
- `client.renew(transport, responder, waiter, random, certificate, names, kind, max_polls)` is `issue` with the old certificate named in `replaces`, which is what lets a CA exempt the renewal from rate limits.

`Issued.chain.certificates` holds the parsed `x509.Certificate` values, leaf first, and `Issued.chain.pem` the chain as the CA sent it.

## External Account Binding

ZeroSSL and Google Trust Services want the account tied to an account at the CA. Make an `acme.Eab` from the key ID and the HMAC key the CA gave you (a `Secret<Bytes>`) and call `client.new_account_with_eab(transport, eab, contact, terms_agreed)` in place of `new_account`. The request carries the account key's JWK MACed with HS256 (`std.jws.sign_hs256`). `Eab.new` refuses an empty key ID or key, and the HMAC key is a `Secret` that is never exposed. `Store.open_client` makes an account without a binding, so with such a CA build the `Client` yourself with `acme.Client.new(directory, key, allow_loopback)`, register it with `new_account_with_eab`, and keep what it made with `Store.save_account_key` and `Store.save_account_url` so the next start uses `with_account`. A CA that rejects the binding answers a problem, which is an `AcmeError`, as for any other request.

## Choosing a CA

The directory URL is the only difference between CAs. These come from the research note and were read from each CA's pages when it was written, so check them before you rely on one:

| CA | Directory URL | EAB |
| --- | --- | --- |
| Let's Encrypt, production | `https://acme-v02.api.letsencrypt.org/directory` | No |
| Let's Encrypt, staging | `https://acme-staging-v02.api.letsencrypt.org/directory` | No |
| ZeroSSL | `https://acme.zerossl.com/v2/DV90` | Yes |
| Google Trust Services | `https://dv.acme-v02.api.pki.goog/directory` (staging under `test-api.pki.goog`) | Yes |
| step-ca (a private CA you run) | its own | Commercial software only |

Use a staging directory while you test: its rate limits are far higher. Buypass stopped issuing in 2025 and is not listed. No CA's root is built into `std.acme`; the certificate your program serves is checked by whoever connects to it, and the chain the CA sent is parsed with [`std.x509`](x509.md) and must name every name you ordered.

## The pieces

Each is in the API reference (`oskac doc std.acme` prints it).

- **`std.acme`** has two layers. Pure functions over bytes need no capability and take the `http.Response` the CA sent: `parse_url`, `parse_directory`, `parse_account`, `parse_order`, `parse_authorization`, `parse_problem`, `error_from_response`, `new_account_body`, `new_order_body`, `key_authorization`, `poll_order` and `poll_authorization`, so a recorded transcript of a CA tests them with no network. `Client` is the driver: it signs each request, keeps the replay nonce, retries one `badNonce`, and sends through a `Transport` (a trait; `HttpsTransport` is the one over [`std.http`](http.md), and a test supplies its own).
- **`std.jws`** makes the signed requests: `sign_jwk` (for the first request, which carries the public key), `sign_kid` (every later one), `sign_hs256` (the EAB), and `public_key`, `jwk`, `thumbprint` and `thumbprint_of_jwk` (RFC 7638).
- **`std.base64url`**: `encode`, `decode` (of untrusted text, strict about padding and unused bits), and `es256_raw` and `es256_raw_from_der`, which turn an ECDSA signature into the fixed 64-byte form ES256 uses.
- **`std.ecdsa.sign(key, digest)`** signs with a `Secret<Bytes>` P-256 key and gives the signature as a `Secret`, or `None` for a key that is not 32 bytes in range. The nonce is the deterministic one of RFC 6979, so you cannot pick, repeat or bias it, and no branch or address depends on the key. The account key algorithm is ES256; Ed25519 and RSA signing are not built for ACME.
- **`std.x509_csr`** writes the request that finalizes an order: `x509_csr.create(key, names)`. See [Certificates and the root store](x509.md#writing-a-certificate-signing-request).
- **`std.http`** has `http.Request.post`, `http.post` and `http.send`, and reads `Replay-Nonce`, `Location` and `Retry-After` with `response.header(name)`. See [HTTPS GET](http.md#posting-a-body).

The authority a program holds is visible in `oskac check` and `oskac audit`: a `HostConnect` for the CA, a confined `DirRead` and `DirWrite` for the keys, `Random` for the keys and `Clock`, and the `AcmeDomain` narrowing.
