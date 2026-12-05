# Initial security review records

These notes support the exact records in `exceptions.json`. They are not a
blanket acceptance of a scanner, package, directory or severity. The initial
review uses the supplied security assessment and the checked-out sources at
`2bd6d38215ddc4217b3f6cde0bd8fa30d93ce1cb`, with new scanner results reviewed on
2026-09-30. Records expire on 2027-02-20, the date the
[re-review of 2026-11-22](#re-review-of-every-record-2026-11-22) set, and remain
visible in gate summaries. The repository owner is responsible for replacing the
dependency or renewing a specific assessment with current evidence.

## Public source fixtures

The initial Gitleaks findings were exact public values in isolated JWT/connection
tests, the RFC 6455 example handshake nonce, upstream mediasoup documentation and
tests, and two scalability-mode enum strings. They are not credentials enrolled
in any service. Each exception binds both the complete value and its original
file path. A different value in the same test, or that value in another file,
does not inherit the exemption.

The primary source scan uses neutral filenames so upstream default filename
allowlists cannot omit lockfiles, minified sources or binary extensions. The
private evidence map retains the original path and source digest. The reviewed
fixture path is translated to one exact neutral filename; a repository-wide
value exemption is never generated. The supplementary Git range scan retains
the original paths and includes redaction as well.

## GitHub Actions portability findings

The installer the `superfluous-actions` records of this section review is the
immutable `dtolnay/rust-toolchain` action at
`89b12181fb390509a0842a86cc55eeb8eb928c1d`; its reviewed source has SHA-256
`88e5ba8078257c53aadfc8097bff99a3a7e1a5fb210343faa19528e2e21f2e91`.
The later server signing-input port adds one exact installer review at
`ci.yml#jobs/release-prepare/steps/1/uses`. It uses that same immutable action and
Rust 1.99.0 after credential-free checkout. Its job has only contents/read and
runs after the unchanged ten required gates, keeping the late UTC expiry check
in that phase. Compilation has no explicitly supplied token and no signing
permissions. The separate signer receives the original four files and five
metadata files as disjoint data artifacts; it neither compiles nor executes this
helper. Installer source, official HTTPS bootstrap boundary and the 2026-11-29
expiry are unchanged. A prior hosted source-controller compilation took forty
seconds. This job's cold time and actual Rust preparation still require hosted
measurement; its fifteen-minute preparation allowance retains the old caller's
budget. This record exempts no source, artifact, signature or runtime check.

On 2026-10-24, the manual development-artifact workflow adds one exact
`superfluous-actions` review for
`release-artifact.yml#jobs/artifact/steps/1/uses`. The immutable
[`89b12181fb390509a0842a86cc55eeb8eb928c1d` action source](https://github.com/dtolnay/rust-toolchain/blob/89b12181fb390509a0842a86cc55eeb8eb928c1d/action.yml)
was re-read: explicit `toolchain: 1.99.0` reaches the rustup install unchanged.
It retains the official HTTPS rustup bootstrap and bounded checksum-propagation
retries; bootstrap bytes are not independently checksum-pinned. Checkout disables
persisted credentials, compilation receives no token, and the workflow has only
contents/read permission. The source-built native controller runs before Docker
authority and retains blocking source, custody, process and payload checks. This
workflow retains a development artifact without release authorization, signing,
image publication or deployment. No artifact or restored cache selects installer
source or arguments. The record binds only this action feature and YAML location,
expires on 2026-11-29 and exempts no security check. Cold hosted compilation and
actual Docker build/export timing remain unmeasured.

Ten initial Zizmor findings have narrow records:

- Two informational `superfluous-actions` findings refer to the pinned Rust
  toolchain installer. The maintained local `act` image must bootstrap the
  repository toolchain; it does not have the same preinstalled tools as a hosted
  GitHub runner.
- Eight low-severity `self-repository` findings refer to six specific invocations
  of the maintained native-toolchain composite action and two same-revision
  reusable workflow calls. GitHub supports the newer
  `$/.github/actions/...` syntax, but the supported `act` 0.2.89 parser recognizes
  only `./` as a local action. The exact action source is obtained by checkout
  without persisted credentials. No step replaces the checkout with another
  repository before invoking the composite.

Each record binds the audit ID, hash of the actual action feature and complete
symbolic workflow location. An added use, changed action reference or moved
step requires review. The two high-severity `GITHUB_ENV` findings were corrected
by declaring the OpenSSL paths in workflow environment mappings. Missing
concurrency controls were also corrected; neither category is exempted.

The scheduled mutation job adds one exact `self-repository` review for its
native-toolchain invocation. It uses the same checked-out action and has no
intervening source replacement. Its separate mutation cache namespace and
private compiler outputs do not supply production release artifacts. The
existing local-action syntax rationale applies to this additional call site.

On 2026-10-03, two additional informational `superfluous-actions` findings were
reviewed for step 2 of `security-fast` and `security-deep` in `security.yml`.
The actual local fast job at `984c4d8` failed before its shared checks because
`rustup` was absent; both jobs previously invoked it directly. The existing
`dtolnay/rust-toolchain` action at
`6bed0761d98439e5a578e2877258200ad565ba87` bootstraps missing rustup, exports its
binary path and installs the explicitly selected Rust 1.98.1 toolchain. Its
bootstrap uses the official HTTPS rustup installer; this review does not claim
that the installer bytes are independently checksum-pinned. The two records
bind the action reference and each exact job location, retain the 2026-11-29
expiry and leave the shared checks blocking.

The later change to optional local vendor analysis removes the `security-deep`
hosted job and its obsolete review. Of those two historical records, only the
`security-fast` installer review remains active.

Using the existing compiled npm PATH publisher moves that fast-job installer
from `security.yml#jobs/security-fast/steps/3/uses` to `steps/2/uses`, before
npm setup. The immutable `89b12181fb390509a0842a86cc55eeb8eb928c1d` action and
explicit Rust 1.99.0 are unchanged, as are the fingerprint, official HTTPS
bootstrap boundary and 2026-11-29 expiry. Node's authenticated npm installer
still runs first within its setup step; the helper only publishes the fixed
owned npm directory. Checkout retains disabled credentials and the source
security gate remains blocking. Hosted cold compilation time is unmeasured.

On 2026-10-05, the same informational installer finding was reviewed for
`codeql.yml#jobs/source-analysis/steps/5/uses`. The Rust matrix entry installs
1.98.1 only when its exact evaluated database is absent. The maintained local
`act` runner needs this bootstrap before Cargo-backed extraction. The action
remains pinned to `6bed0761d98439e5a578e2877258200ad565ba87`; the version matches
`rust-toolchain.toml`. The official HTTPS rustup bootstrap has the same supply
boundary described above. This additional exact record expires on 2026-11-29;
it does not exempt extraction, query completion, cache validation or findings.

On 2026-10-21, compiled CI fingerprints and local execution receipts require
the pinned Rust toolchain before cache lookup and native-library setup. The
maintained local runner has no rustup; calling `rustup` directly cannot supply
that bootstrap. Six exact installer-action locations were reviewed: the
`automation`, `rust-lint`, `rust-test`, `browser` and local-only `required` jobs
in `ci.yml`, and local-only `source-analysis` in `codeql.yml`. Each uses the
already-reviewed immutable `89b12181fb390509a0842a86cc55eeb8eb928c1d` action with
explicit Rust 1.99.0. Checkout still disables persisted credentials; repository
source fixes all installer arguments. The official HTTPS bootstrap boundary
and 2026-11-29 expiry remain unchanged. Three existing local-native-action
review locations and the existing CodeQL Rust installer location move by one
step; their action bytes, fingerprints and scope are otherwise unchanged.
Receipt verification and all source/security gates remain blocking.

Selecting CPython 3.14.8 for the Unicode 16 manifest oracle moves only the
Rust test job's existing installer review from `steps/1/uses` to `steps/2/uses`
and its native-toolchain composite review from `steps/5/uses` to `steps/6/uses`.
Both action references, fingerprints, rationales and the 2026-11-29 expiry are
unchanged. This location update adds no exception for the Python setup action;
the source and action security checks remain blocking.

The compiled branch-tip subject check moves only the automation installer from
`ci.yml#jobs/automation/steps/3/uses` to `steps/2/uses`, ahead of that check.
Its immutable action, Rust 1.99.0, official HTTPS bootstrap boundary and
2026-11-29 expiry are unchanged. The check receives only the complete selected
Git revision, executes a fixed bounded Git command and prints no commit text.
Checkout still disables persisted credentials; no token is supplied to
compilation. Invalid subjects now incur toolchain setup and cold compilation
before rejection; hosted Linux runtime has not been measured.

The compiled required-job policy moves that job's installer to
`ci.yml#jobs/required/steps/1/uses` and also uses it on hosted runners. Checkout
still disables persisted credentials, followed by the same immutable action and
explicit Rust 1.99.0. No token is supplied to compilation. The policy requires
success from exactly the ten declared correctness/security jobs; hosted stored
CodeQL health and local execution evidence remain separate blocking checks.
The official HTTPS bootstrap boundary, action fingerprint and 2026-11-29 expiry
are unchanged. Added hosted compilation cost has not been measured on GitHub.

The local evidence-copy commands add exact installer reviews at
`ci.yml#jobs/image-database/steps/1/uses` and
`ci.yml#jobs/deployment/steps/1/uses`. Both follow checkout with persisted
credentials disabled and use the same immutable action and explicit Rust 1.99.0.
Both installers now also run on hosted runners: image-database uses compiled
cache-output policy, and deployment uses compiled production-image build and
verification policy. The database hint still delegates to the existing Python
reference; it neither produces cache bytes nor replaces an online update/scan.
The maintained local image needs the same installer to supply rustup before compiled
evidence preservation can run, including after an earlier job-step failure.
No token or restored artifact selects the installer or its arguments. All
original copy guards and required security, freshness and release checks remain
blocking. The official HTTPS bootstrap boundary, action fingerprint and
2026-11-29 expiry are unchanged. Added hosted compilation cost has not been
measured on GitHub.

The cache-retention port adds one exact installer-action review at
`cache-retention.yml#jobs/retain/steps/1/uses`. It uses that same immutable action
and explicit Rust 1.99.0 to build the maintenance binary before the scoped
GitHub token is supplied. The successful same-repository main-push trigger,
credential-free checkout, API allowlist, complete-inventory checks and exact-ID
deletion limits remain enforced. The official HTTPS bootstrap boundary and
2026-11-29 expiry are unchanged; this record does not authorize a wider action
scope or weaken maintenance authorization.

The analyzed-database cache key now uses compiled tooling on hosted Rust jobs.
The existing exact `codeql.yml#jobs/source-analysis/steps/1/uses` installer review
also covers that Rust matrix entry before cache lookup, while retaining local
receipt bootstrap for the other matrix entries. The redundant installer on a
database miss and its old step-6 review are removed. The immutable action,
explicit Rust 1.99.0, credential-free checkout, official HTTPS bootstrap boundary
and 2026-11-29 expiry are unchanged. A database hit still avoids fresh extraction
but now incurs the tool build; this review makes no hosted cold-time claim.
Restored databases still require source/receipt validation, regenerated reports
and current policy.

The CodeQL helpers are now the compiled security gate. The existing exact
`codeql.yml#jobs/source-analysis/steps/1/uses` installer review, re-reviewed
2026-11-18, covers every matrix entry: its guard is removed because each
language builds the gate once before pin verification, analysis and finding
policy. The immutable action, explicit Rust 1.99.0, credential-free checkout,
official HTTPS bootstrap boundary and 2026-11-29 expiry are unchanged. The
build receives no step or job token, and no artifact, pull-request value or
restored cache selects its source or arguments. The added hosted compilation
cost has not been measured on GitHub.

The native-DTLS Rust port adds one exact informational installer review at
`ci.yml#jobs/native-dtls/steps/2/uses`, only when its input cache misses. It uses
the same immutable `89b12181fb390509a0842a86cc55eeb8eb928c1d` action and explicit
Rust 1.99.0 after checkout with persisted credentials disabled. No token or
restored executable selects the installer or its arguments. The official HTTPS
rustup bootstrap is unchanged; its installer bytes are not independently pinned
by this review. The fingerprint and 2026-11-29 expiry are unchanged. Native
assertions, group/log/namespace cleanup and final marker publication remain
blocking, with the same 12-minute step and 25-minute job ceilings. Lookup-only
cache reuse binds the expanded Rust/Cargo/config/workflow inputs and restores
no native executable. Cold hosted compilation and real native runtime remain
unmeasured for this port.

The manual generator-image owner adds one exact informational installer review
at `load-generator-image.yml#jobs/image/steps/1/uses`. Credential-free checkout
is followed by the same immutable `89b12181fb390509a0842a86cc55eeb8eb928c1d`
action and explicit Rust 1.99.0 before compilation or Docker authority. The
[reviewed action source](https://github.com/dtolnay/rust-toolchain/blob/89b12181fb390509a0842a86cc55eeb8eb928c1d/action.yml)
retains its official HTTPS rustup bootstrap when absent and bounded retries for
official-server checksum propagation failures; this does not independently pin
the bootstrap installer bytes. No token, artifact or restored cache selects
installer source or arguments. This location keeps the existing fingerprint
and 2026-11-29 expiry. The fixed build/cache/artifact recipe and all source,
process, resource, payload and publication checks remain blocking. The job
ceiling remains 45 minutes; cold bootstrap and compilation time are unmeasured.
This review adds no native-toolchain or candidate installer and does not apply
to another workflow location or action reference.

On 2026-10-23, the separate hosted Ops producer and signer-input admission add
two exact informational installer reviews at
`ci.yml#jobs/ops-build/steps/1/uses` and
`ci.yml#jobs/ops-release-security/steps/1/uses`. Both select Rust 1.99.0 through
the same immutable action after checkout with persisted credentials disabled.
Hosted rustup availability does not establish that this exact version is
installed or selected. The pinned action source was re-read; its official HTTPS
bootstrap when rustup is absent remains a runtime trust boundary, without an
independent checksum claim for installer bytes. No candidate artifact, token or
cache selects the installer arguments. The producer has read-only repository
permission. Only the separate signer, after the canonical required jobs and
producer succeed, receives OIDC/attestation permission and signs the three
independently admitted Ops subjects. These records retain the existing feature
fingerprint and 2026-11-29 expiry. They waive only the informational redundant
installer finding at these two locations; source, provenance, artifact and
runtime checks remain blocking. Hosted cold timing is not established by this
review.

## Account-room action reference

On 2026-10-18, the new manual-only account-room experiment produced one
low-severity `self-repository` finding at
`performance.yml#jobs/account-room/steps/1/uses`. Its exact feature is
`./.github/actions/native-toolchain`, with SHA-256
`7d65041123978cf420877842e3f127995a022f851b87c4b322a0a4ea398c9df6`.

[GitHub's July 30 announcement](https://github.blog/changelog/2026-07-30-reference-same-repository-actions-with-self-repository-syntax/)
confirms that `$/` resolves an action from the running commit. Replacing this
single call with `$/.github/actions/native-toolchain` removed the new finding
under checksum-verified Zizmor 1.30.1, but checksum-verified actionlint 1.7.12
rejected that reference as an action missing its ref. The supported syntax is
therefore blocked by the maintained syntax checker. This review retains the
existing `./` form at this one call site until that checker supports `$/`.

The job requires both `workflow_dispatch` and `only=account-room`. Its pinned
checkout disables persisted credentials and supplies the exact running source;
no step replaces that checkout before the composite runs. The action receives
only the fixed cache namespace. Job permissions inherit `contents: read`, and
the workload creates isolated loopback accounts, PostgreSQL and media resources
without production or signing credentials. The exact finding, feature hash and
symbolic location expire on 2026-11-29. Other locations, changed action source
references and all remaining workflow checks require their own assessment.

## Account-room public-origin CodeQL flow

On 2026-10-18, [alert 953](https://github.com/swiftraccoon/simplestChat/security/code-scanning/953)
reported `rust/cleartext-transmission` under CodeQL 2.27.1. The recorded path
starts at the whole local `account` container in `load_test.rs:3641`, enters
`AccountSession::refresh`, and reaches `format!(self.origin)` as a request URL.
The pinned query's account-name heuristic taints the container and receiver; it
does not show a password, token or cookie flowing into that URL. This query
has no loopback exemption.

The request URL contains a validated public origin and the fixed
`/api/auth/refresh` path. Account workloads require a plain literal loopback
IPv4 WebSocket endpoint. The included account helper also rejects userinfo,
query, fragment and paths other than `/ws`, and its HTTP client disables
redirects and proxies. The manual hosted experiment creates its own local
accounts and disposable server/database. Fixture passwords and cookies are
intentionally transmitted in separate request bodies or headers over this
loopback transport; this review approves the reported public-URL taint in that
owned fixture and does not approve remote cleartext authentication.

Rust extraction maps the sink to the parent `include!` at
`load_tests/bin/load_test.rs:57`. A parent-file hash alone would fail to bind
the actual helper's guards. CodeQL identities now also hash the complete,
bounded closure of committed literal Rust includes. Both SARIF and stored
alert checks use that identity. Unsupported dynamic includes, cycles, escaped
paths, edited files and symlinks fail closed. A module-only committed edit
changes the fingerprint and loses approval; a focused regression proves this
for both gate paths. Existing reviewed Rust files have no include closure and
retain their previous identities.

The exact record in `codeql-review-2026-09-30.json` includes the parent hash
and all 12 included-file hashes, including `account_session.rs`. Its new
fingerprint is
`codeql:c5ab569d37088053fc385a7863c99df0b53b6050339199be1f020146baea10c9`;
the exact scope is `load_tests/bin/load_test.rs:57:57:5:47`. The review expires
on 2026-11-29. It adds no query exclusion and authorizes no remote dismissal.

On 2026-10-19 the workspace change (`61578db87ad7d0e1be8046008ac6a4582d78abaa`)
made the helper an ordinary module, `load_tests/src/account_session.rs`; the
parent `load_tests/bin/load_test.rs` and its `include!` closure no longer exist.
The record now binds that module file's complete hash and the sink's own range
`load_tests/src/account_session.rs:274:274:19:62` (the request-URL `format!`), with fingerprint
`codeql:0a072f64dd733d355d8e57a20da2d0f1aa4cd6513e9fe39544934a3b11373142`.
Rationale, owner, scope semantics and the 2026-11-29 expiry are unchanged, and the
include-closure identity stays in force for any future literal include.

### October 18 account-conversation source refresh

CodeQL 2.27.1 run
[39096512724](https://github.com/swiftraccoon/simplestChat/actions/runs/39096512724)
analyzed `428576bda5f78167f169913940dcd9458539b5a4` and reported the same
public-origin flow, rule, message digest and `57:57:5:47` primary range. The
complete delta from the prior reviewed source adds only
`account_conversation: None` to one `cfg(test)` `ChatEntry` constructor in
`load_test.rs` and one in included `chat_load.rs`. The parent SHA-256 is now
`ffd79270fa38b8e5a845b2cf3131ea2253af99d52eac8553e9dfba85d0fedeac`;
`chat_load.rs` is
`6c62b897f5d14bce4925118ca4edfa8ca073621ee7010c1fed596f436cb75442`.
`account_session.rs`, its endpoint validation, credential handling and refresh
request are byte-identical, as are the other ten included files. The actual
reported URL still contains only the validated public loopback origin and
fixed refresh path.

The replacement fingerprint is
`codeql:74802ebd681ace190d6a54d6fa04bd7803b18c1f0580b0e5ce2ebb0530c73275`.
The review binds all 12 included-file hashes and source revision
`673c93fb2d09b5cdc932de2871c5493b26eb5186`, preserves the original rationale,
owner, scope and 2026-11-29 expiry, and removes the superseded fingerprint.
This is an exact identity refresh of the previously reviewed owned fixture;
it does not approve remote cleartext credentials or add a general test/query
exclusion. Static policy replay is distinct from a new analyzer run.

## Cache retention trigger

On 2026-10-05, the high-severity `dangerous-triggers` finding for
`cache-retention.yml#on` was reviewed against the complete workflow and its
retention helper, whose owner is now `crates/ci/src/retention`. Its feature
SHA-256 is
`60b335d5888cbd8f0bfc149534de1747011b3fb170702cb69d34688fb75731ec`.

The `workflow_run` event matches completed CI on main. Before checkout, the job
also requires this repository, a successful push event, main as the source
branch and this repository as the source repository. It therefore does not
execute fork or pull-request code with the maintenance token. Checkout is
pinned and selects the triggering SHA without persisted credentials. No
artifacts or cached code are downloaded or executed by this workflow.

The helper independently fetches the run from GitHub and requires its exact ID,
CI workflow name and path, successful completed push status, both repository
identities, main branch and requested SHA. It rejects a SHA that is no longer
current main, including before each proposed deletion. It then re-fetches the
inventory, re-plans retention and checks the cache ID, key, ref, version, size,
creation time and recent access. Unknown families, other refs, the latest entry
in each namespace and recently used or created entries remain protected.
The fixed API allowlist can delete only cache IDs in this repository, with a
100-deletion ceiling and a 240-second deadline. No source, run or artifact
endpoint can be deleted. A concurrent GitHub eviction cannot be locked by this
helper; refreshed retention protects the remaining current copies before each
request, and the objects involved remain disposable build caches.

The job grants `contents: read` and `actions: write` for this narrow operation;
its helper defaults to dry-run outside the explicitly applying workflow.
`crates/ci/src/retention/retention_tests.rs` exercises the rejected run states,
stale main revisions, complete inventories, recent-use protection, re-planning
and forbidden deletion endpoints without issuing API mutations, and
`crates/ci/src/automation/pins/cache_retention_workflow.rs` pins the trigger
guards. The review
expires on 2026-11-29 and covers only this exact trigger feature and location.
Changing the guards, checkout provenance, token scope or helper deletion
boundary requires renewed assessment; no other trigger finding is suppressed.

## Scheduled check notification trigger

On 2026-10-15, the `dangerous-triggers` finding for
`scheduled-check-alerts.yml#on` was reviewed against the complete workflow and
`build/scheduled-check-alerts.mjs`. The completion trigger names seven maintained
scheduled workflows and filters main. The job additionally requires this exact
repository, its main branch and a scheduled or manually dispatched source run.
Checkout selects trusted main with persisted credentials disabled. No triggering
source, artifacts, logs or caches are downloaded or executed.

The helper independently verifies the run's repository, source repository,
workflow name/path, ID, attempt and commit through GitHub before using its outcome.
It selects the latest completed result and requires every full-workflow job
before closing an issue, preserving failures through diagnostic-only successes. The
token can read contents and run metadata and write issues. Its fixed API routes
can create or update only this repository's issues; an update requires the exact
workflow marker on an issue authored by `github-actions[bot]`. Requests refuse
redirects and have time and response-size bounds. No shell command contains
trigger-provided text. Notification tests cover trust boundaries, out-of-order
events, reruns, repeated failures, recovery, partial success and transport limits.

## Rust dependency health

The audit distinguishes these health warnings from vulnerability-class results:

| Package | Advisory | Review basis |
| --- | --- | --- |
| `atty 0.2.14` | RUSTSEC-2024-0375 | Unmaintained terminal detection in native build dependencies |
| `atty 0.2.14` | RUSTSEC-2021-0145 | Windows handle-alignment issue; supported production target is Linux |
| `instant 0.1.13` | RUSTSEC-2024-0384 | Unmaintained target-specific timing dependency |
| `paste 0.1.18` | RUSTSEC-2024-0436 | Unmaintained build-time procedural macro dependency |
| `basic-toml 0.1.10` | RUSTSEC-2026-0374 | Unmaintained template configuration parser, reached only through the vendored worker's flatbuffers code generation at build time |
| `chrono 0.4.45` | RUSTSEC-2026-0543 | Unmaintained date and time library used by the server and required by sqlx; informational, no vulnerability reported and no patched release |
| `rand 0.7.3` | RUSTSEC-2026-0097 | Narrow custom-logger/reseed interaction; no affected production path was identified in the supplied assessment |

The gate runs against the current advisory database and permits only the exact
advisory/package/version triples. Another advisory for the same crate or another
version fails. Warning-class findings remain counted, rather than being hidden
with a global command-line ignore list. These reviews do not establish that an
unmaintained dependency is safe indefinitely.

The duplicate budget is an explicit inventory of the reviewed Cargo graph.
`cargo deny` also checks licenses, allowed source origins, wildcard dependencies
and the forbidden bundled-OpenSSL crate. Duplicate reductions pass; new groups
or versions require a focused budget review. No dependency subtree is ignored.

### Unreachable libsqlite3-sys advisory (2026-11-09)

[RUSTSEC-2026-0459](https://rustsec.org/advisories/RUSTSEC-2026-0459)
(CVE-2026-119375, GHSA-72w2-rjgg-q729) reports that SQLite before 3.54.0, which
`libsqlite3-sys` 0.6.0 to 0.38.2 bundle, can return uninitialized page-cache
memory when a process opens a database together with a sibling `-wal` file of a
different page size. The attack vector is local: the process must open a file
pair that a less trusted party wrote. `libsqlite3-sys` 0.39.0 bundles the fixed
SQLite 3.54.0. Unlike the health warnings above, this is a vulnerability-class
result. On the review date the pinned cargo-audit 0.22.2, with advisory
database `ba4d1245f77987d28e7a7f119ed21ad844c11f57`, reports it for
`libsqlite3-sys` 0.37.0 as the only finding without a record.

`Cargo.lock` (blob `5888e853f3539faf425484f9dca42b45992826a2`) names
`libsqlite3-sys` 0.37.0 only as a dependency of `sqlx-sqlite` 0.9.0, the SQLite
driver that `sqlx` 0.9.0 and `sqlx-macros-core` 0.9.0 declare optional. The
enabled features of both name that driver only through weak `sqlx-sqlite?/`
entries, such as `sqlx-sqlite?/json`, which keep it in the lockfile without
enabling it. A scratch crate whose `sqlx` enables only `postgres` and
`runtime-tokio` locks no SQLite driver; adding `json` locks both crates, and
`cargo tree -i libsqlite3-sys` still prints nothing. The workspace's only `sqlx`
dependency disables default features and enables `postgres`, `runtime-tokio`,
`tls-native-tls`, `uuid`, `chrono`, `json`, `derive`, `macros` and `migrate`;
no member feature refers to `sqlx`. At review, `cargo tree --locked
--workspace --all-features --target all -e all -i libsqlite3-sys` printed
nothing, as did the same inversion for `sqlx-sqlite`, while `sqlx-postgres`
showed its feature paths: no workspace target, feature or platform compiles or
links the crate today.
cargo-deny's feature-resolved graph agrees; its advisory check against the same
database reports only the `basic-toml` and `paste` health warnings listed
above. The gate runs cargo-deny only for bans, licenses and sources, and no
cargo-deny advisory waiver exists, so the record is for cargo-audit alone.

The patched line cannot be locked. On the review date the crates.io API lists
`sqlx` 0.9.0 and `sqlx-sqlite` 0.9.0 as the newest releases, and
[`sqlx-sqlite` 0.9.0](https://crates.io/api/v1/crates/sqlx-sqlite/0.9.0/dependencies)
requires `libsqlite3-sys` `>=0.30.1, <0.38.0`. In a scratch crate that enables
the SQLite driver, `cargo update -p libsqlite3-sys --precise 0.39.0` fails on
that requirement.

The exact `RUSTSEC-2026-0459` record for `libsqlite3-sys@0.37.0` expires on
2026-11-29 with the other dependency reviews. At the time, the hosted audit applied a separate fixed
ignore. The required fast gate now owns the hosted verdict and reads the exact
exception ledger. Its regression test
`libsqlite3_sys_stays_outside_the_linux_build_graph` in
`crates/security/src/fast/tests.rs` runs `cargo tree --locked --offline --workspace --all-features --target
x86_64-unknown-linux-gnu --target x86_64-unknown-linux-musl -e all -i
libsqlite3-sys` and fails closed if `libsqlite3-sys` enters the x86_64 Linux
gnu and musl graphs, which the server image and the Ops artifact are built
from, of any workspace member with all features. It runs offline in the
workspace test job, so it needs no network. The fast gate's exact
`libsqlite3-sys@0.37.0` scope binds the advisory and the version.
The test binds the never-compiled premise for those Linux graphs; builds for
other platforms, such as the controller on macOS, rest on the dated
`--target all` evidence and the voiding condition. Enabling any SQLite driver
feature, or adding another SQLite crate that locks 0.37.0, voids this review
before its expiry. Revisit when `sqlx` releases a SQLite driver that accepts
`libsqlite3-sys` 0.39 or newer: update the lock to the fixed line and remove
the record, the `--ignore` and the test together.

### Local-CI workflow parser (2026-10-21)

The `xtask ci-evidence` migration pins `serde-saphyr 2.0.0` with only its
deserializer feature. The [upstream release](https://docs.rs/crate/serde-saphyr/2.0.0)
and packaged source were reviewed: this maintained parser uses `granit-parser`
and forbids unsafe code in its own library. That statement does not cover its
transitive dependencies. The dependency is confined to repository automation;
it adds no production server or browser dependency and needs no advisory waiver.

The caller first bounds each regular, nonsymlink workflow document to 1 MiB.
Its [parser options](https://docs.rs/serde-saphyr/2.0.0/serde_saphyr/) explicitly
limit structural depth to 64, aliases and anchors to 1,024 each, retained and
replayed events to 100,000, and alias replay depth to 32. Only one YAML document
is accepted. Include features are disabled and custom tags are rejected.
Last-wins duplicate keys, YAML 1.1 booleans and merge keys retain the Python
safe-loader policy; duplicate receipt publication and unknown receipt fields
remain rejected. Tests compare real workflow receipts byte for byte with the
Python reference and exercise matrix drift, stale identities, aliases, merges,
duplicate keys, recursive aliases, depth limits, excess aliases, custom tags
and multiple-document refusals. No dependency warning is suppressed.


### Dependency refresh (2026-10-05)

The update from `e0bff7aef860a407bf9718a891e0b34a9960ceeb` keeps the
source/license policies and exact duplicate-version budget. Latest rtc and
rtc-dtls 0.21 require pem 3.0.6 while their latest rcgen 0.14.10 requires pem
4.0.0; this split is confined to the optional load-test client. Current ICU
derives require synstructure 0.14.0 while asn1-rs-derive 0.5.1 (used by the
current WebAuthn certificate parser) still requires 0.13.2. Those two exact
splits are reviewed; disappeared groups and obsolete skip entries are removed.
The remaining groups retain their upstream-required version lines, with the
reviewed compatible patch releases recorded in the exact budget. No wildcard
allowance or dependency-advisory suppression is added.

The immutable Rust installer action was reviewed at
`89b12181fb390509a0842a86cc55eeb8eb928c1d`. It uses repository-controlled
version/component inputs and the existing official HTTPS rustup bootstrap;
its new retry loop is bounded to five attempts for official-server checksum
propagation errors. The four existing portability exceptions retain their
original scopes and expiry.

Historical native CodeQL findings and public-fixture exceptions remain bound
to their original 0.17.0/0.27.0 sources. They do not transfer to the upgraded
vendor tree. Source scanning of that tree remains optional local work.

### Exact legacy Python license metadata (2026-10-05)

basedpyright 1.40.2 and Meson 1.12.1 omit `License-Expression`. Their
checksum-authenticated PyPI wheels were downloaded and the packaged license
texts reviewed. The narrow mapping in `crates/security/src/licenses/metadata.rs`
binds package name, version, complete PEP 658 metadata SHA-256 and locked wheel
SHA-256. Unknown declarations still fail; no general classifier or free-text
license inference is introduced. The normal license allowlist still applies.

| Release | Packaged license | License-text SHA-256 | Interpretation |
| --- | --- | --- | --- |
| [basedpyright 1.40.2](https://pypi.org/project/basedpyright/1.40.2/) | `basedpyright-1.40.2.dist-info/licenses/LICENSE.txt` | `f7c936bc43f132b08497ac952e9376cbc102e5eedb4bf6ec902ea8442bd9c68d` | MIT |
| [Meson 1.12.1](https://pypi.org/project/meson/1.12.1/) | `meson-1.12.1.dist-info/licenses/COPYING` | `cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30` | Apache-2.0 |

The existing standalone Ansible linter is GPL-3.0-or-later. Its 26.9.0
controller-only update has a separate exact identity review, confined to
`ops/ansible/requirements.txt`; it is not linked into or shipped with the server.
The authenticated wheel's `ansible_lint-26.9.0.dist-info/licenses/COPYING`
SHA-256 is `3972dc9744f6499f0f9b2dbf76696f2ae7ad8af9b23dde66d6af86c9dfb36986`.
The check binds its wheel and metadata hashes, manifest, version and expression.
It does not add GPL to the application/image license allowlist or authorize
other packages, versions or artifacts.

### Python lint tool locks retired (2026-11-23)

No lock declares basedpyright 1.40.2 any more. `build/python-requirements.txt`,
which pinned it beside Ruff and their stub and Node wheels, is removed with the
repository's last Python, so the fast gate no longer audits that file and its
exact metadata mapping leaves `REVIEWED` in
`crates/security/src/licenses/metadata.rs`. The Meson 1.12.1 and certifi
mappings stay. The recorded reference answers keep the retired mapping and lock,
and their replays name both as removed.

### Python CodeQL identity review after dependency pins (2026-10-05)

Run [37268650754](https://github.com/swiftraccoon/simplestChat/actions/runs/37268650754)
reported three prior Python findings with changed whole-file identities.
The complete `e0bff7a..3db0a47` delta in `test_automation.py` changes only four
expected runtime package versions; both non-HTML Jinja uses and their fixed
fixture inputs are unchanged. The delta in `release_container_harness.py`
changes only the PostgreSQL and Caddy digests; `write_new` and all eight calls
are unchanged. Only the public fixture CA and sanitized report use mode 0644;
private evidence retains mode 0600 and exclusive creation. Those three exact
reviews are rebound to the current CodeQL report and independently checked file
hashes, retaining the original scope and expiry. No source finding is hidden by
a test-directory exclusion.


The 2026-10-05 Planus 1.3 and current async dependency upgrade removes 16 obsolete
Cargo declaration records and replaces seven with authenticated current releases:
Planus/codegen/lexer/translation/types 1.3.0, ascii-canvas 4.0.0 and string-interner
0.19.0. Their locked archive checksums, packaged manifests and complete MIT/Apache
notices match the retained evidence. The review now contains 25 current records;
no older package identity remains allowed by that evidence. The duplicate budget
shrinks from 41 to 31 groups: exact bit-vec 0.8.0, foldhash 0.1.5 and hashbrown
0.15.5 branches follow bit-set 0.8 and string-interner 0.19's published constraints.
Nineteen obsolete version exemptions are removed from `deny.toml`; no wildcard
version or source exemption is added.

### Capacity artifact archive reader (2026-10-21)

The load generator pins `tar` 0.4.46 with default features disabled. Its
[seekable entry reader](https://docs.rs/tar/0.4.46/tar/struct.Archive.html#method.entries_with_seek)
validates tar/PAX metadata; the application never calls an unpack operation or
applies archive paths, ownership, modes or timestamps to the host. Physical
headers are bounded before extended metadata is parsed: eight headers, eight
KiB per PAX body, 144 MiB per archive, 128 MiB per result file and eight MiB per
summary. Exactly the fixed result basenames may be written, through a fresh
0700 directory descriptor and exclusive 0600 files. Required members, types,
duplicate names and terminal blocks are checked before any result is written;
the host manifest is published after successful transfer, validation and hashes.

Links, sparse entries, ambiguous duplicate PAX keys and path redirection are
refused. The duplicate-key refusal is deliberate: the retained Python reader
uses the last PAX value, while this tar reader uses the first. Ordinary tar/PAX
fixtures retain reference parity. Tests use owned archives, including metadata
and size attacks; they do not contact an engine. This dependency assessment
adds no advisory or license exception.

The Podman benchmark collector reuses that reader for stopped containers and
publishes its fixed JSON names directly in the existing private run directory.
The separate handshake profile admits only `handshakes.pcap`, at most 64 MiB
inside a 65 MiB archive. Both profiles use the same bounded physical-header,
PAX, link, sparse-entry, duplicate and path rules. Copies stream to new private
archive/stderr files; validation starts only after the owned engine command has
stopped and closed both sinks. Failed copies and timeout markers retain their
archives without a successful collection manifest. Container references are
verified immutable IDs, and no archive member selects a host path.

The publication boundary retains the run and extraction directory descriptors
through manifest creation and archive cleanup. It rechecks visible directory
bindings and each output's device, inode, size, modification and change times
before and after publication. Cleanup checks the archive binding again and
removes a failed manifest only while its name still identifies the owned inode.
Owned race fixtures cover directory replacement and extracted-file mutation
during the final archive digest. These snapshots do not lock out subsequent
writes by another process running as the same filesystem owner.

### Offline release archive reader (2026-10-21)

The operations crate reuses the exact `tar` 0.4.46 dependency with default
features disabled for read-only Docker/OCI validation. It never extracts or
loads an image. The original archive is limited to 8 GiB and hashed before
metadata interpretation. Retained directory/file descriptors bind the read to
its initial identity; checks before and after reads and seeks refuse changes
between the raw admission pass and the normal mature-reader pass. Successful
validation includes final binding checks and explicit descriptor closes.

Admission limits are 100,000 logical members, 200,000 physical headers, 8 KiB
per local extension/name, 16 MiB of aggregate names and 1 MiB per JSON member.
One local PAX or GNU long-name extension is supported before a member. Global
PAX, sparse entries, links, ambiguous or combined extensions, duplicate PAX
keys and PAX size redirection are refused. These are explicit supported-domain
limits; they do not claim every archive accepted by Python's tarfile reader.

Docker/OCI metadata policy retains the Python reference, including field types,
validation order, selected config and ordered layer identities. Whole-transfer
hashing does not add independent layer-payload digest checks. Diagnostics expose
only fixed identity fields; config bytes can contain private environment values
and remain outside serialization and Debug output. Tests use owned tiny archives,
Python oracles and mutation fixtures, with no engine or real image. No new
dependency version, advisory waiver or license exception is added.

### Local operations ELF reader (2026-10-22)

The operations executable inspector adds exact `object` 0.40.0 with default
features disabled and only `read_core`, `elf` and `std`. The
[registry record](https://crates.io/api/v1/crates/object/0.40.0) reports a
non-yanked 2026-08-01 release, Rust 1.85 minimum and Apache-2.0 OR MIT license,
already permitted by dependency policy. The
[upstream repository](https://github.com/gimli-rs/object) had activity through
2026-10-12 at review. The primary
[RustSec package directory query](https://api.github.com/repos/RustSec/advisory-db/contents/crates/object)
returned no published package entry at review; this is a point-in-time check,
not an assurance against undisclosed defects. No advisory waiver is added.

The selected [features](https://docs.rs/crate/object/0.40.0/features) add only
the already locked `memchr` dependency. Other formats, write/build APIs and
compression, including flate2/ruzstd, remain disabled. Callers use the mature
[low-level ELF readers](https://docs.rs/object/0.40.0/object/read/elf/index.html),
not a new general parser. Before any parser-controlled cached read, first-party
code bounds program headers and dynamic entries to 8,192 each, interpreter data
to 4 KiB and dynamic strings to 1 MiB. At most five read regions totaling under
2 MiB enter the cache. No sections, symbols, notes, compressed data or machine
instructions are interpreted or mapped for execution. Malformed/extended table
counts, ambiguous singleton fields and nonzero hidden dynamic entries after
termination are refused.

PT_DYNAMIC's file offset must agree with its virtual address through exactly
one complete file-backed LOAD mapping. Dynamic/string ranges intersecting any
other LOAD memory range, including partial or zero-fill overlaps, are refused;
inert decoy-table fixtures cover these aliases. PT_INTERP is read at its bounded
file offset, matching Linux's
[ELF loader](https://github.com/torvalds/linux/blob/master/fs/binfmt_elf.c).
This is a conservative supported metadata domain, not a complete loader model.

Mapping admission uses the explicit Linux x86-64 4 KiB base-page domain. The
kernel's elf_map rounds LOAD addresses down and file extents up to pages;
elf_load can zero-fill through page boundaries. Consequently all nonempty
LOAD memory spans are rounded with checked arithmetic, sorted within the
8,192-header budget, and refused if any pages overlap, even when the original
table declares no dynamic segment. File/virtual offsets must be page-congruent.
The complete original program-header table must have one file-backed mapping;
any PT_PHDR must match its offset, address and size exactly. Linux derives
AT_PHDR from LOAD/e_phoff, while musl's
[dynamic linker](https://git.musl-libc.org/cgit/musl/plain/ldso/dynlink.c)
can derive a base address from AT_PHDR and PT_PHDR. Inert fixtures cover page
replacement of dynamic strings/tables and of the program-header table itself,
zero-fill shadows, exact page boundaries and contradictory PT_PHDR declarations.

Original SHA-256 covers every byte of a nonempty regular file up to 256 MiB.
The retained Snapshot checks reads/seeks and final namespace/file stamps and
closes descriptors before returning success. Output contains only hashes,
counts, fixed architecture/type labels and linkage booleans; no candidate
strings or paths. Tests use inert bytes, owned file mutation/alias fixtures,
the actual Python metadata parser where domains overlap, and an empty-PATH CLI.
No candidate executes. No interpreter/NEEDED entries does not prove musl
provenance, signed source identity or ABI/runtime compatibility. An actual
controlled musl build, authenticated separate artifact and owned Debian 13
runtime evidence remain prerequisites before host installation or replacement
of Python. Global production RPATH flags remain unchanged by this slice.

### Local Ops source inventory (2026-10-22)

The nonexecuting Ops build-plan inventory adds a direct edge to already locked
`rustix` 1.1.5 with defaults disabled and only `fs`/`std`. It adds no package,
version, advisory waiver or license exception. The existing first-party tooling
already uses this maintained dependency's descriptor-relative
[directory reader](https://github.com/bytecodealliance/rustix/blob/v1.1.5/src/backend/libc/fs/dir.rs).
It avoids a new unsafe/getdents parser or path-based recursive enumeration.
Directory names, counts, depth, retained descriptors, file sizes and aggregate
bytes are bounded before further traversal/allocation. Retained nofollow file
and directory bindings, original-byte hashes and explicit File close attempts
precede success; the reader's transient internal cursor uses its RAII close.
Namespace checks detect observed changes, not atomicity or same-user exclusion.

Only the fixed selected-input profile is measured. Complete Cargo I/O closure,
source revision and authenticated compiler/registry/runtime inputs are separate
future obligations. Structured unresolved recipe slots cannot start a child or
substitute an ambient executable. Neither the plan nor an empty evidence map
is a producer receipt, authenticated provenance or a musl/runtime claim.

### Offline Ops registry parsing (2026-10-22)

The offline registry importer pins maintained `toml` 1.1.8+spec-1.1.0 with
defaults disabled and only `parse`, `serde` and `std`. Its
[published feature list](https://docs.rs/crate/toml/1.1.8%2Bspec-1.1.0/features) and the
locked crate source were reviewed: MSRV 1.85, MIT OR Apache-2.0, and the default
80-level deserializer RecursionGuard remains enabled (`unbounded` is absent).
The narrow lockfile schema also caps original input at 4 MiB, package/registry
counts, identity strings and output names. Duplicate keys and deep arrays or
dotted tables have meaningful refusal tests; no replacement TOML parser exists.
The lock adds only this package, `serde_spanned` 1.1.2, `toml_datetime`
1.1.2+spec-1.1.0, `toml_parser` 1.1.5+spec-1.1.0 and the optional locked
`toml_writer` 1.1.3+spec-1.1.0; existing `winnow` is unchanged. On the review
date the primary RustSec package-directory queries for these five names returned
404. That is a dated database observation, not an absence-of-vulnerabilities
claim; the ordinary locked advisory/license gates remain required. No advisory
waiver, license exception or production-server runtime edge is introduced.

The direct `tar` edge reuses already locked 0.4.46 with defaults disabled and
the existing `flate2` Rust backend. Complete original compressed bytes must
match the caller-selected lock checksum before either mature parser sees them.
Single-member gzip EOF/CRC/ISIZE and unconsumed-input checks are distinct from
raw tar header/extension budgets and complete zero terminal-padding checks.
Only regular files, directories and bounded GNU-longname records are admitted;
PAX, links, sparse and special entries refuse. No `unpack` API, archive ownership
restoration, imported-code execution or material acquisition is used. Fresh
nofollow descriptor-bound outputs are normalized, read back and independently
inventoried before explicit closes and bounded fixed public replay. The
[Cargo directory-source contract](https://doc.rust-lang.org/cargo/reference/source-replacement.html)
does not authenticate registry origin or establish a resolved build graph,
toolchain readiness, compiler sandbox or complete filesystem/network isolation.

The `automation-references` job and its
`ci.yml#jobs/automation-references/steps/2/uses` toolchain step were removed on
2026-11-07 together with the Python reference comparisons, so that record is
retired from the active ledger. The other `dtolnay/rust-toolchain` reviews in
this section are unchanged; the required-job policy now demands ten
correctness/security jobs before signing.

## Re-review of every record (2026-11-22)

Every record of `exceptions.json` and the runtime source review were re-reviewed
before their 2026-11-29 expiry. Each record's exact scanner, fingerprint and scope
was compared with current scanner output: the fast gate at
`a8e9ce1468c8741b4f2b9b17f8c1fd5d68eb24e6` for Zizmor, Cargo Audit (advisory
database `55e1c3dfbd834237a05bbbf7b50ba3b5be27b662`, all 484 locked packages) and
the Gitleaks tree scan with its public-fixture allowlists; Rust CodeQL 2.27.1 at
the same revision; and the hosted run of
`174905c2ef523d4ff9c36371c57665e35ae5732a` for the JavaScript/TypeScript, Python
and Actions CodeQL policy reports and for the image tier of the `linux/amd64`
image `sha256:fcf0cf801b5475a630bfd5fe916980d955f25f8aa816ec28261bf9953b69b410`
(every layer's secret findings and the licences of all 418 packages). The commit
between the two revisions changes no JavaScript, Dockerfile or server source: it
deletes Python files, workflows and playbooks and edits Rust tooling and its
tests. A record is active when that output names its exact identity, and dormant
when the scanner covered its scope and named nothing for it, or when its scope no
longer exists in the checkout; a dormant record leaves the ledger. A record whose
scope exists but no output covers is unverified and is renewed. Every kept record
expires on **2027-02-20**; no fingerprint, scope, owner, rationale or reachability
text changed.

| Scanner | Records | Active | Unverified | Removed | Kept |
| --- | --- | --- | --- | --- | --- |
| codeql | 99 | 39 | 0 | 60 | 39 |
| zizmor | 31 | 31 | 0 | 0 | 31 |
| gitleaks | 30 | 30 | 0 | 0 | 30 |
| image-license | 30 | 28 | 1 | 1 | 29 |
| cargo-audit | 8 | 4 | 0 | 4 | 4 |
| Total | 198 | 132 | 1 | 65 | 133 |

All 31 Zizmor findings match their records. The self-repository and trigger
reviews still describe their workflows: each local composite follows a
credential-free checkout that nothing replaces, and the two `workflow_run`
triggers keep their repository, branch, event and permission guards. Both source
public fixtures are still allowlisted by their reviewed entries and still hold
their values. The image outcome waives all 28 reviewed secret regions and 28 of
the licence records. The 39 active CodeQL records bind the current bytes of their
files, so every flagged line holds its reviewed text. Cargo Audit still reports
`libsqlite3-sys` 0.37.0, `basic-toml` 0.1.10, `chrono` 0.4.45 and `paste` 0.1.18.
No patched release of the last three exists; `libsqlite3-sys` 0.39.0 fixes
RUSTSEC-2026-0459, but `sqlx-sqlite` 0.9.0, still the newest release, requires
`>=0.30.1, <0.38.0`.

Removed records:

- Cargo Audit RUSTSEC-2024-0375 and RUSTSEC-2021-0145 (`atty` 0.2.14),
  RUSTSEC-2024-0384 (`instant` 0.1.13) and RUSTSEC-2026-0097 (`rand` 0.7.3): none
  of these packages is locked any more. The hosted Rust audit ignores only
  RUSTSEC-2026-0459.
- CodeQL alerts 1, 4 and 9–18 (JavaScript), 19–23, 28, 29, 31 and 32 (Python)
  and 59–65 (Rust). The files of alerts 19–23, 28 and 29 no longer exist. The
  benchmark harnesses' `js/http-to-file-access` findings (alerts 9–18) are still
  reported, at other lines and file digests, as unreviewed Medium advisory
  findings, which do not block. The other identities produce no finding. The
  [review JSON](codeql-review-2026-09-30.json) keeps each observation as it was
  reviewed, with disposition `retired`, and its test refuses an exception for any
  of them.
- The 32 native CodeQL records (alerts 70–101). Each binds a member of
  `vendor/mediasoup-sys-0.17.0`, which is no longer in the checkout (the vendored
  worker is `vendor/mediasoup-sys-0.19.0`), so no scan of this repository can
  report those scopes again. The
  [native review JSON](codeql-native-review-2026-09-30.json) keeps each
  observation with disposition `retired`, and its test refuses an exception for
  any of them. Analysis of `vendor/` remains an optional local check. A local
  `--include-vendor` run reports every native finding of the 0.19.0 tree as
  unreviewed; that was already so before this re-review, because the 0.17.0
  scopes could not match them.
- The `util-linux-core` 2.41.5-1 licence record: the image holds 2.41.6-1, waived
  by its own record. The 2.41.5 row of the canonical runtime evidence stays
  historical; the licence tests substitute the 2.41.6 package and refuse the
  2.41.5 scope.

The one unverified record is the `aarch64` `libstdc++-static` 16.2.1-2 licence
record: no ARM image was scanned.

The November [runtime source review](runtime-source-review.json) bound its `src`
tree, `Cargo.toml`, `Cargo.lock` and `vendor/integrity.json`; the vendored
mediasoup trees, native inventory and name switch are unchanged, and its profile
file is `ops/src/release/profile.rs`, the source of `simplestchat-ops release
profile`, in place of the retired Python profile helper. The production
source delta since its previous binding adds no process execution, dynamic
loading, locale conversion or outbound destination, and the server's Linux
dependency graph only loses `jsonwebtoken`, `signature` and `zeroize_derive` and
takes two patch releases. That review was made on 2026-11-22 and expires on
**2027-01-21**, the 60 days a source review may cover.

The dated `review` blocks inside the licence and secret evidence files keep their
original dates: no gate reads them, and later evidence binds earlier files by
SHA-256.

## Managed runtime and workflow source review (2026-12-04)

The managed runtime assessment covers the working source delta from
`b5bdbe381154ad5c093db13bcd8cbf640657312f` to the exact server tree
`fe483e61bb3c312b3a656f21d37f58f8e125cccc`. Bandwidth reporting follows the admitted
room membership. Chat and ICE messages require explicit correlation. Startup
checks the validated chat constraint through the existing SQLx connection.
Worker lifetime tracking uses the existing in-process initializer. Database session checks and task deadlines use
the existing SQLx and Tokio dependencies. The manifest adds the derive_more
Debug derive and the lockfile updates pin-project-lite to 0.2.19. The four
vendor trees, native inventories, release profile and name-switch configuration
retain their reviewed identities. The assessment retains the January 21 expiry.
The image gate separately checks each shipped artifact. [Runtime source review](runtime-source-review.json)

The two modified workflows narrowed browser diagnostic uploads to selected files.
CI also delegates its Rust advisory verdict to the required fast gate.
Zizmor 1.30.1 scanned the resulting workflows offline and reported 16 existing findings in `ci.yml` and one in
`browser-compatibility.yml`. All 30 findings in the working-tree Zizmor report
matched their existing feature digest and workflow route. The six affected
CodeQL source bindings retain the February 20 expiry. [CodeQL source review](codeql-review-2026-09-30.md#candidate-rust-source-review-2026-12-04)
