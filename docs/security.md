# Security checks and release enforcement

Security evidence is layered. Source scanners inspect declared dependencies and
specific code patterns; authorization tests exercise application decisions;
optional local native sanitizers inspect runtime behavior; image checks inspect
the bytes that will be shipped. A passing layer does not substitute for another.
The repository uses the same maintained first-party checks locally and in
GitHub Actions. Source analysis of `vendor/` and native sanitizer/replay suites
run only through explicit local opt-in; they are not automatic or required CI,
scheduled, publishing, deployment, or complete local-CI checks. Dependency/image
audits, authenticated build inputs, and functional native/application tests
remain enforced.

## Run the shared checks

Start from the repository root with Python 3.12 or newer, Git, ShellCheck, Node/npm
and the Rust toolchain declared in `rust-toolchain.toml`. The source tiers are
commands of the `simplestchat-security` crate. The gate puts that Rust toolchain
first on the search path of everything it runs. It installs authenticated scanner
binaries and a separate hashed Python environment for the Python-packaged
scanners under ignored `.cache/` directories, outside the Cargo target cache.
The refreshed RustSec Git database uses `.cache/security-rustsec-db`; keeping its
Git metadata outside `target/` prevents Rust cache pruning from breaking later audits.
The first run needs network access to the pinned distributions and current
advisory databases. Installation and database failures fail the check.

```sh
cargo run --locked -q -p simplestchat-security -- fast
cargo run --locked -q -p simplestchat-security -- fast --base FULL_ANCESTOR_COMMIT_SHA
cargo run --locked -q -p simplestchat-security -- deep
cargo run --locked -q -p simplestchat-security -- image check sha256:FULL_IMAGE_ID
```

Every invocation writes its evidence into a new private directory, `--output DIR` or one below the ignored `results/`,
and prints where it is; `summary.json` there holds only the names of the checks,
how they ended and how long they took.

Optional vendor analysis is selected separately on a local machine:

```sh
cargo run --locked -q -p simplestchat-security -- fast --include-vendor
cargo run --locked -q -p simplestchat-security -- deep --deep-check native --include-vendor
```

`--base` names the commit the push started from (CI passes the event's
`before` id, or a pull request's base): the secret scan, the dependency license
review and the action pin review compare the current tree with that commit.
When the base is not an ancestor of the head, which only an owner-authorized
force push produces, there is no range to compare: the secret tree scan still
covers every current byte, while the secret range scan, the dependency license
review and the action pin review are skipped with `skipped_base_not_an_ancestor`
recorded in the evidence. The next ordinary push compares against the rewritten
head as usual.

`--include-vendor` is rejected when `CI`, `GITHUB_ACTIONS`, or `ACT` is present
in the environment. It does not provide a workflow opt-in or a deployment gate.

`--base` adds the explicit committed Git range to the source and uncommitted-diff
secret checks and identifies newly introduced dependency versions, hashes and
action pins. It must be a full ancestor commit SHA. CI supplies the PR base or
previous push revision; complete local CI uses the recorded remote-main ancestor
so all unpublished commits are covered. Without `--base`, dependency comparison
uses `HEAD` for working-tree iteration. Current-tree vulnerability scans always run.

Each invocation creates a new private `results/security.<tier>.*` directory.
Use `--output /private/new-directory` to select a different, nonexistent output
directory. For the fast and deep source tiers, choose an external directory or a location
under the checkout’s `target/` or `results/`. The tiers resolve the parent and refuse other
in-checkout locations before creating evidence, in line with the Semgrep check they run.
The final `summary.json` records the tier, each completed command,
status, elapsed time and any fixed failure identifier. A failed process, omitted
report or incomplete check cannot become a passing summary. Raw reports remain
private and are not printed to the terminal.

The source gate records the initial and final file inventories and revision.
Concurrent source changes fail that run; rerun after edits settle. Ignored build
outputs, local credentials and operator files are outside the source inventory.
Do not store maintained source or scanner policy under an ignored path.

The default deep tier runs the first-party source gate and application policy
mutations. With explicit local `--include-vendor`, it also analyzes vendor
sources and runs native ASan, UBSan and finite reviewed parser replay. Native
checks need an explicitly owned Docker engine; `--engine podman` selects a local
Podman engine. See [native security](native-security.md) for resource limits and
input provenance. They do not initiate a continuous fuzzing campaign or contact
a deployment.

Mutation checks require the documented native compiler, locked Cargo cache and
checksum-pinned static OpenSSL prefix. `--openssl-prefix` defaults to `OPENSSL_DIR`
or the checkout's `target/openssl-4.1.1`. The runner builds a private source copy
and measures assertions over selected pure role, label and password policies.
See [mutation checks](../security/mutation/README.md) for platform support, limits
and failure interpretation. Unsupported tool platforms fail explicitly.

Use `--deep-check mutation` for application mutations or
`--deep-check native --include-vendor` for the optional local native component.
The default remains `--deep-check all`, with native checks included only when
the local vendor opt-in is present. Scheduled CI runs application mutations;
it never runs the vendor/native analysis tier. Summaries identify the selected
scope and do not imply optional checks were executed.

The image tier needs the selected immutable production image on a Linux amd64
Docker host and a clean source checkout. It exports that exact image once, with
the checkout's own `simplestchat-ops release build` run through the pinned
toolchain's `cargo run --release`. When the canonical exporter already ran,
supply `--artifact-dir /private/canonical-release` to scan those same archive
bytes.
The tool never rebuilds an image to stand in for the requested ID. Case-insensitive
filesystems and noncanonical exports fail. See [image security](image-security.md)
for detailed archive, scanner, database, license and ELF contracts.

CI prepares fresh Grype database bytes in an independent required job while the
production image builds and its disposable release fixture runs. Each job owns
its own engine, including the local ACT runner. Cache generations bind the
scanner pin, main-versus-untrusted namespace and upstream database archive
checksum, so an intraday database update can publish new bytes. Publication uses
the generation actually reported after validation, including when upstream
rotates after the initial cache lookup. Only database bytes and their checked
hash receipt are reused. The image job always performs its own online update,
status/age/hash validation and fresh vulnerability scan. A late preparation or
cache-publication race uses the normal cold update. An unavailable descriptor
hint falls back to the checked scanner/trust cache prefix while the mandatory
online updater still runs. The image build never waits for the preparation job.
The speedup depends on when preparation finishes and whether its cache entry is
available.

## Blocking source checks

| Check | Enforced policy | Important boundary |
| --- | --- | --- |
| Actionlint | Workflow syntax, expression and embedded shell checks | Does not establish application authorization. |
| Zizmor | Offline, pedantic analysis with inline/config ignores disabled | Exact reviewed portability findings remain visible. |
| Gitleaks | Redacted current-tree and change-range scans with exact public-fixture exceptions | Pattern detection cannot recognize every secret or encoding. |
| Semgrep | Local tested rules; complete explicit target and rule inventories | Scope and limits are documented in the rule pack. |
| Cargo audit | Current RustSec database and all reported advisories | Reviewed exact dependency-health warnings are counted. |
| OpenSSL freshness | The pin must match the vendor's latest stable release across all series | Complements advisory databases; does not establish coverage of other native libraries. |
| Cargo deny | Approved licenses, crates.io origins, banned crates and dependency constraints | A separate exact duplicate budget covers the all-feature graph. |
| Pip audit | All four hashed Python requirement sets: the Ansible controller's, the scanners' and the native worker build's two | Uses current package advisory service responses. |
| Npm audit | Both web and browser-harness lockfiles | Lockfile audit remains necessary for bundled JavaScript. |
| Changed dependency licenses | Authenticated npm release metadata and every hash-locked Python wheel use the existing license allowlist | Changed unsupported locks or unknown declarations fail; unchanged dependencies are not reclassified. |
| Changed GitHub Actions | Exact-ref licenses and current reviewed/malware advisory feeds, with release versions bound to immutable action pins | Unresolved affected versions or incomplete metadata fail; no workflow code is downloaded or executed by this check. |
| Squawk | New PostgreSQL migrations, using their SQLx transaction mode and the deployed major | The fixed existing-migration baseline forbids edits to old SQL; inline rule suppressions are forbidden. |
| Runtime configuration | Maintained rendered container restrictions and configuration invariants, as pins of the tooling tests (`cargo test -p simplestchat-ci`), not as a step of the gate | Source tests cannot prove live kernel or provider state. |

SQL migrations use transaction-aware lint by default. The exact first-line SQLx
marker `-- no-transaction` is accepted only for one `CREATE INDEX CONCURRENTLY`
statement. Those files are still linted with no rule exclusions. A generated
scanner input prefixes the maintenance connection's literal statement and lock
timeouts from `src/db.rs`; those settings cannot be placed in the migration's
SQL batch because PostgreSQL would treat it as an implicit transaction. Missing
or nonliteral startup budgets fail this check. Startup verifies that both chat
lookup indexes are valid and ready, and refuses to retry a migration over an
incomplete named index left by an interrupted concurrent build.

The current-tree secret gate projects tracked or nonignored first-party files,
including binaries and lockfiles, into bounded printable ASCII under neutral
filenames. `vendor/` is excluded from both current-tree and Git-diff source
scans unless explicitly included locally. The complete identity snapshot still
binds dependency and build-provenance checks; shipped-image scanning retains
bundled dependency bytes.
An actual-detector canary must pass first; original/projection hashes and byte
counts identify what was scanned. Prefix overhead and free disk are checked
before writing. Fixture reviews retain their exact original path and value.
Coverage includes contiguous ASCII credentials and supported encodings; UTF-16,
encrypted/compressed content and strings split by nonprintable bytes are outside
that scope. Git history checks cover textual diffs. The
[source coverage guide](../security/README.md#source-secret-coverage) documents
the limits and real-engine tests. Broad community Semgrep packs are not a
blocking substitute for the curated rules and their positive/negative fixtures.

Migration lint uses a generated private configuration with no rule or path
exclusions. New SQL cannot contain inline Squawk suppression directives, and
both the process status and the structured findings must report success.

The OpenSSL freshness check fetches the official current-release page over HTTPS
without redirects or inherited credentials, under a 35-second process deadline,
1 MiB response ceiling and 16 KiB error ceiling. It requires exactly one stable
archive per listed series and exact equality between the highest stable release
and the native manifest's version. A newer stable major, minor or patch release,
empty or ambiguous page, network error or changed response layout fails the gate.
Prereleases are excluded, and no release causes an automatic pin change.
The private receipt records the observed versions,
timestamp and source-page/native-manifest hashes. Every fast run, including the
daily scheduled source gate, refreshes this observation. Vendor releases can
precede vulnerability-database affected-package mappings; this check closes that
specific delay for OpenSSL without treating a current version as vulnerability
clearance or changing any pinned source automatically.

Scanner subprocesses have deadlines, byte ceilings and owned process-group
cleanup. Their environment drops inherited credentials and scanner overrides.
The host account and checkout remain trusted; these checks do not defend against
an administrator changing the interpreter or checked source during execution.
The Python environment's hash-named receipt records a completed installation,
not a fresh hash of every installed package on each run. Native scanner resolution
does verify each installed executable and companion library hash.

See [tool inputs](../security/README.md) for exact installation/update commands,
[review records](../security/reviews.md) for initial exceptions, and the
[Semgrep pack](../security/semgrep/README.md) for its precise production scope.

## CI topology and scheduling

`ci.yml` invokes the security and CodeQL workflows at the caller's exact source
revision. No secrets are inherited. Main pushes and optional pull requests run
the shared first-party source/dependency checks and the Rust, database, browser,
functional native DTLS and production-image suites. Vendor source analysis and
native ASan/UBSan/replay have no hosted jobs. A signed release is eligible only after
all required jobs succeed; a skipped or failed dependency is not release approval.

Daily security runs refresh advisory results even when source has not changed.
The daily mutation job checks selected application policies. CodeQL runs
`security-extended` for ordinary CI, with full reports on both PRs and main;
diff-informed query filtering is disabled so whole-file review identities are
checked consistently. Scheduled and manual CodeQL runs add `security-and-quality`
in separate `quality-advisory` categories. Rust also retains its
security report and current policy checks in those runs; the other three
languages select the advisory suite. The broader categories remain advisory;
findings still need triage. The reusable
workflow's `security_gate` input defaults to true, preserving CI's security
categories and exact High/Critical review enforcement.

`scheduled-check-alerts.yml` tracks failures of Security, infrastructure restore,
Performance, Browser compatibility, CodeQL, Canary and Public availability.
A failed scheduled or manual main run opens one GitHub issue assigned to
`swiftraccoon`; repeated failures update it, and another failure after recovery
reopens it. Configure GitHub notification delivery for issue assignments and
subscriptions. A successful full workflow closes its issue. Cancelled runs,
obsolete run attempts and partial diagnostic runs cannot close an incident.
The notifier reads run metadata only and publishes run links, outcomes and commit
identities; scanner findings, artifacts and logs remain outside issue bodies.

Automated CodeQL covers first-party Actions, JavaScript/TypeScript and Rust with
`vendor/` outside the configured source-analysis scope; the repository tracks no
Python, which the CodeQL Python extractor refuses to analyze. It has no
native C/C++ job, including on scheduled and manually dispatched workflows.
Rust can restore a complete evaluated database only when its exact source,
tool/query, scope, build-environment and path identities match. Bundle integrity,
extraction metadata and archived source bytes are validated before use. On a
hit, the pinned CLI reuses its own query results and regenerates SARIF; evidence
identifies the original evaluation revision and query reuse. Current finding
policy runs every time. A miss performs real extraction and query evaluation;
an invalid restored entry fails. See the [cache contract](testing.md#run-ci-locally).

The [complete local CI runner](testing.md#run-ci-locally) uses the same three
first-party languages, pinned analyzer/query packs, source scope and original-SARIF
policy. `security/codeql-toolchain.json` authenticates the
platform bundles. For a focused component on a clean committed tree:

```sh
cargo run --locked -q -p simplestchat-security -- codeql local --revision "$(git rev-parse HEAD)" \
  --language javascript-typescript --output "$PWD/results/codeql-javascript"
```

Use a fresh output directory. Omitting `--language` runs the three first-party
languages the checkout has sources of (Actions, JavaScript/TypeScript and Rust),
the only languages `--language` may name and `codeql upload-ready` may accept
without a vendor scan; `--suite all` also runs advisory queries on the same extracted
databases. Local health requires real rule coverage and complete reports. GitHub's stored-analysis
ingestion check and OIDC signing remain hosted publication steps, not local
security checks or locally fabricated receipts.

For optional local vendor analysis, add `--include-vendor`. Without `--language`
this selects all five supported languages. Python and native C/C++ have sources
only in the vendored worker, so both require the flag, and that is why the pin
in `security/codeql-toolchain.json` keeps their extractors and query packs;
native C/C++ also needs a Linux environment with the pinned OpenSSL prefix:

```sh
cargo run --locked -q -p simplestchat-security -- codeql local --revision "$(git rev-parse HEAD)" \
  --include-vendor --language c-cpp --suite all \
  --openssl-prefix "$PWD/target/openssl-4.1.1" \
  --output "$PWD/results/codeql-native-local"
```

The optional native scan compiles the real worker under the analyzer and checks
observed DTLS, STUN, SCTP and RTP compilation. Its source integrity, complete
queries and exact review policy remain active. It is rejected in CI environments
and cannot be required by the hosted or complete local-CI aggregate.

After ordinary analysis, every language job validates its original SARIF through
`simplestchat-security codeql triage sarif`. Unreviewed High and Critical findings fail the
job even when the scanner process itself succeeds. Each exception binds the
query, analyzer version, primary range, rendered-message digest and complete
source identity. Generated native files require authenticated upstream archive
and maintained-overlay evidence. Missing or incomplete analysis fails the gate.
For first-party Rust, that identity also binds the bounded transitive closure of
committed literal `include!` sources, since extraction can locate an included
expression at its parent macro. A module-only edit invalidates its review even
when the parent is unchanged. Unsupported dynamic includes, root escapes,
symlinks, cycles and exceeded traversal limits fail closed.

The required aggregate also runs `simplestchat-security codeql triage health` against
GitHub's stored analysis records. For each of the three stored security categories, the
newest record must match the caller's exact ref and commit, contain executed
queries, and have no error or warning. A successful upload or green analysis job
does not establish successful ingestion. The check reads the current ref before
and after bounded, uncached API requests; missing, stale or inaccessible evidence
blocks signing. It reads no exception ledger or source archives. Only compact
analysis identities/counts or a fixed failure code are retained.

This aggregate uses `contents: read` and `security-events: read` with the workflow's
`GITHUB_TOKEN`, including fork PR merge refs; it has no mutation or signing
permission. GitHub permits [read permissions for fork workflows](https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-syntax#permissions),
and the [analysis-list API](https://docs.github.com/en/rest/code-scanning/code-scanning#list-code-scanning-analyses-for-a-repository)
requires read access. API authorization failures fail the same gate without a
credential fallback or a fork-specific skip.

The [exact review procedure](../security/codeql-review-2026-09-30.md) separates
local enforcement, read-only GitHub plans and authorized false-positive dismissal.
Remote dismissal alone never exempts a finding from the repository gate. CI
publishes compact policy reports, analysis summaries or fixed failure codes as
downloadable artifacts. Valid original or regenerated SARIF is submitted to
GitHub code scanning, including when current finding policy fails; raw scanner
working directories are not published. Scheduled quality analysis stays advisory.

Only SARIF jobs receive `security-events: write`. PR jobs receive no deployment
credentials or signing permission. Native, Rust and image caches include explicit
trust and architecture boundaries, with no PR cache fallback into main builds.
The pinned local `act` runner remains a privileged execution environment: run
only trusted changes inside the documented disposable engine.

After the aggregate gate succeeds, the main-push signer attests four subjects:
the original image archive, SPDX SBOM, runtime proof and OpenVEX disposition.
The signed predicate binds the remaining release metadata. Default deployment verifies
the signatures against the exact repository, workflow, source revision, run and
attempt before remote operations; required runtime source reviews must also
remain unexpired. Unsigned builds are ineligible for that default path. An
explicit operator-requested [force deployment](../ops/ansible/RELEASES.md#explicit-force-deployment)
can use a verified exact-revision unsigned artifact without waiting for CI or
attestation. It records the override and retains artifact, workload-lock,
backup, readiness and rollback safeguards; it does not report skipped checks as
passed. See the [release procedure](../ops/ansible/RELEASES.md).

The daily [disposable Debian VM check](../security/vm/README.md) selects and
authenticates that same signed release, applies the real host and application
configuration twice, installs the signed Ops executable and stages the release
through the production delivery and `release stage`, then checks host
permissions, service policy and an isolated backup restore from inside the guest.
It runs on an owned local KVM guest and accepts no external target. This adds
host evidence beyond the container fixture; public DNS/TLS, provider firewalls,
TURN and encrypted off-host backup delivery remain separate operational checks.

## Main-branch rules

Publish directly to `main` after focused checks relevant to the change. The
complete [local CI gate](testing.md#run-ci-locally) remains available when full
verification is needed; running it before every push is not mandatory. Report
unrun checks rather than implying full verification. Pull requests and another
person's approval are not required. The maintained
`Main history protection` ruleset prevents deletion and force pushes, with no
bypass actors. It does not require a GitHub check before accepting a push.

Correctness and security remain release requirements. Every main push runs the
shared CI checks, including the four first-party CodeQL categories, exact finding
reviews and the production-image policy. The release signer requires the successful aggregate;
default deployment accepts only its verified artifact for that exact main revision.
A failed main run cannot publish a signed passing release. The explicit force
path above is the separate unsigned deployment override. Local results cannot
substitute for GitHub's OIDC signature or manufacture hosted analysis receipts.

`security/rulesets.json` is the desired history policy; GitHub's API records the
currently enforced policy. Reconcile the maintained ruleset with:

```sh
cargo run --locked -q -p simplestchat-security -- rulesets plan
cargo run --locked -q -p simplestchat-security -- rulesets check
cargo run --locked -q -p simplestchat-security -- rulesets apply --revision FULL_GREEN_MAIN_COMMIT_SHA
```

`plan` reports differences; `check` also exits nonzero on drift. `apply` updates
only the named history ruleset and reads back its complete parameters. It requires
a clean checkout at the exact remote main revision, successful main CI and a
current security CodeQL analysis of each language the CodeQL workflow stores
(Actions, JavaScript/TypeScript and Rust). It rechecks the remote revision
before writes and readback. Changed heads, warnings, missing query coverage and open
first-party High/Critical alerts stop reconciliation. Historical vendor/native
source findings are outside this automatic readiness requirement. Other
repository rules are not changed.
The operator needs repository administration permission; no administration token
enters CI. The previous PR-review and pre-push-check rulesets are reported as drift
if they are still installed, even when history protection matches. They require
an explicit administrative migration; `apply` refuses to silently retain them.
The tool has no deletion, disable or bypass mode.

## Security behavior tests

The [authorization policy inventory](authorization-testing.md) enumerates current
HTTP routes and every WebSocket operation. Tests require policy fixtures when
those inventories change, exercise real handlers, and check rejected sessions,
roles and cross-room state. Database cases use disposable PostgreSQL transactions.
An inventory entry is not itself proof that all races or permissions are correct.

The `runtime_canary` regressions send inert credentials and messages through real
in-process authentication routes and signaling dispatch. They require actual
success/denial events and complete bounded diagnostic capture, then reject
submitted or issued secrets in tracing, metrics, diagnostic exports and URL
surfaces. See [runtime exposure coverage and limits](testing.md#runtime-secret-exposure-regressions).
These tests complement the secret scanner's detector self-test.

The Rust `boundary_properties` filter runs finite normalization, serialization,
limiter and ticket-clock checks. The disposable release fixture adds five fixed
anonymous HTTPS response-policy checks through real Caddy; see
[response policy](response-policy.md). It has no configurable external target,
account mutations, endpoint discovery or active scanner. Existing browser and
database suites remain necessary for authenticated behavior and media lifecycle.

## Evidence, findings and changes

Keep full scanner directories private. They can contain source excerpts, image
configuration, command output, package metadata and candidate secret values.
CI uploads the explicit summaries or the image guide's allowlisted evidence,
never a wildcard over scanner working directories. A redacted report does not
make an unreviewed adjacent file safe to publish.

An exception must name one scanner/fingerprint/scope, its owner, rationale,
reachability assessment, review link and expiry in `security/exceptions.json`.
Malformed or wildcarded records fail the gate. Expiry is enforced for the
selected source scope; optional vendor source reviews are checked when vendor
analysis is explicitly selected locally. Dependency and image reviews always
retain expiry enforcement. Changing a rule class or
severity filter is not an acceptable way to suppress an individual finding.
Reproduce scanner behavior with bounded synthetic fixtures and inspect the
affected source before deciding whether a finding is applicable.

Tool updates are focused changes: authenticate upstream bytes, update the lock,
run actual engine fixtures and relevant image/native integration, and review
changed report formats before accepting them. Advisory database updates remain
dynamic and have explicit freshness checks where the scanner exposes that
evidence. Pinned tooling does not imply permanently pinned vulnerability data.

No layer proves absence of vulnerabilities. Current limitations include native
advisory matching for adapted source subsets, minified JavaScript reconstruction,
real-device behavior, provider firewall policy, and operational backup recovery.
Automated checks cannot invent a human dependency review, license grant or
production capacity guarantee. `cargo-vet` adoption requires actual reviewed
audits; a generated audit file would not establish that evidence.
