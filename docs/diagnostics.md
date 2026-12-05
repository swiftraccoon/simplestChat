# Local server diagnostics

Use opt-in operation traces to locate elapsed time, and native media snapshots
to compare worker forwarding counters with client receipt.
They are separate from [performance comparisons](performance.md): recording,
extra logs and packet capture can change timing. Nothing is uploaded.

## Capture a local session

After the [local build setup](development.md#guest-only-local-ui), run from the
repository root with a new private output directory:

```sh
mkdir -p results
diagnostic_dir=$(mktemp -d "$PWD/results/diagnostics.XXXXXX")
DIAGNOSTICS_PATH="$diagnostic_dir/server-diagnostics.jsonl" \
  cargo run --locked -q -p xtask -- run --skip-web
```

Use only your own test session. Stop with Ctrl-C and wait for the server to exit
before reading the file. The launcher needs an existing web build; on Linux,
set an owned LAN `ANNOUNCE_IP` as described in the development guide.

| Setting | Meaning |
| --- | --- |
| `DIAGNOSTICS_PATH` | Absolute path to a **new** file; parent directory must exist. Existing files and symlinks are not overwritten. Unix file mode is `0600`. Unset means disabled. |
| `DIAGNOSTICS_MAX_RECORDS` | Combined operation/stage record limit: default 10,000, range 1–100,000. The terminal summary is additional. |
| `DIAGNOSTICS_DURATION_SECS` | Recorder lifetime: default 300 seconds, range 1–3,600. This does not stop the server. |

When enabled, invalid settings fail startup. Producers never wait for file I/O: the recorder
uses a 256-record queue, counts full-queue/limit losses, and allows
at most 200 ms to close the writer during shutdown. A completed write or close
is not an fsync/durability guarantee; abnormal exit can leave no terminal summary.
Recorder incompleteness does not change the application's own exit result.

For an automated owned-server run, add `--purpose diagnostic` to the
[local runner command](performance.md#controlled-local-comparison). Full mode
enables server recording, native media samples and generator transport snapshots; the runner reads
the recorder only after server shutdown. It uses a 10,000-record cap and a
300-second lifetime, extended for longer configured runs. Performance and
`--diagnostic-detail capture-only` runs do not enable the recorder.

## Read the results

The runner writes `server-diagnostics-report.json` using the explicitly selected
generator binary's offline reader. To summarize a manually recorded session
after shutdown, build the generator with the
[native prerequisites](../load_tests/README.md#build-and-run) installed:

```sh
cargo build --locked -p simplestchat-load-test --bin load_test
./target/debug/load_test report diagnostics "$diagnostic_dir/server-diagnostics.jsonl"
```

The command starts no runtime or workload. It exits 0 for complete coverage,
1 for incomplete coverage while retaining the JSON report on stdout, and 2 for
invalid arguments. An output failure also exits 1. This standalone check verifies
recording only; retain the server exit status separately. The input must be a
private regular file; final symlinks and special files are refused without
blocking. Lines, records and bytes remain bounded throughout reading.

The pure JavaScript reader remains the reference during migration. Compare the
already-built binary against its fixtures without running a workload:

```sh
LOAD_TEST_REPORT_BINARY="$PWD/target/debug/load_test" \
  node --test load_tests/report-parity.test.mjs
```

Ordinary helper checks do not build the generator; this explicit parity gate
requires `LOAD_TEST_REPORT_BINARY` and skips its native cases when it is unset.

The migration also corrects an existing vocabulary mismatch: the server emits
`close_consumer`, which the earlier JavaScript reader rejected. The reference,
native reader and subprocess report boundary now accept it; historical stage
names remain accepted. These private server and reader vocabularies are still
maintained separately; a shared generated contract remains a follow-up.

The report groups raw durations by operation, stage and outcome, with counts
and nearest-rank p50/p95/p99 in milliseconds. Nested stages can overlap or repeat:
do not add them together or average their percentiles. The interval includes
setup and cleanup, not just the load generator's shared measurement window.

Check the runner's independent results:

| Result | What it establishes |
| --- | --- |
| `workloadPassed` | Generator delivery/attempt checks and room/session cleanup passed. |
| `diagnosticCoverage.complete` | The requested recorder output is valid, nonempty and complete. |
| `mediaDiagnosticCoverage.complete` | Scheduled native media samples and their client correlation meet the coverage checks below. |
| `lifecycleDiagnosticCoverage.complete` | The lifecycle log and phase timeline contain the expected transport, departure and cleanup markers. |
| `serverShutdownPassed` / `serverExit` | The owned server exited with code 0, without a signal or spawn error. Server shutdown gets a bounded 20-second grace. |

Overall `passed` requires all applicable checks. An older server without recorder
support is unavailable coverage, not silent success. Missing/truncated output,
inconsistent counts, dropped/expired records, write failures or unfinished timers
make coverage incomplete. Valid prefix samples remain available as
`recorded_subset`, which is **not** a random sample. Even `all_emitted_records`
covers only instrumented paths during this recorder's lifetime.

For generator attempt evidence, inspect summary `attemptCoverage` version 1 and
per-client `connectionAttempts[].coverage`. Its `stable-publishers` scope checks
each preplanned eligible attempt against distinct stable peers by media kind;
it does not prove complete dynamic fan-out. Older artifacts without these fields
have unavailable attempt coverage. See
[generator success criteria](../load_tests/README.md#what-constitutes-success)
for short tails, setup failures, consumer caps, and measured churn requirements.

## Record contract and current scope

JSONL schema version 1 has `operation` and `stage` records containing fixed
`operation`, `stage` and `outcome` names, numeric `operationId`, nullable numeric
`connectionId`, and monotonic `startedUs`/`elapsedUs`. Operation records have
`stage: null`. IDs are process-local correlation values, not account or room IDs.
The [recorder source](../src/diagnostics.rs) defines the closed vocabulary.

The terminal `summary` reports `accepted` (enqueued), `written` (completed sink
writes), `dropped`, `expired`, `unfinished` (timers still open at recording close),
and `writeFailed`. Accepted records need not all be written after an I/O failure.

Current timing boundaries cover post-admission WebSocket dispatch, reconnect
restore, selected room-join lock/policy/media-setup/membership stages, native
transport/produce/consume/resume work, and text socket writes. Shutdown stages
also log their elapsed time in the application log.

Interpret outcomes narrowly: `ok` is the instrumented result, `error` is a
returned error rather than proof of a service fault, `completed` means an
unclassified future returned, and `cancelled` means the timer was dropped.
`timeout` and `rejected` are used where explicitly classified. Some social
failures are sent as protocol responses while the dispatcher returns `Ok`.

Transport-connect success means accepted connection parameters, not completed
ICE/DTLS negotiation. Consumer-resume success is not first-RTP evidence. Use the
[receive milestones](../load_tests/README.md#locate-the-last-confirmed-receive-milestone)
to check actual client receipt before attributing missing media to a server stage.

Not yet covered: HTTP/DB-pool timing breakdowns, browser stats, password-work
dispatch/execution, and per-message queue residence or cause correlation.
Password permit waiting is measured. Socket-write records correlate by
connection only, not by originating command. Parsing failures and pre-dispatch
admission rejections do not produce operation traces. Reserved stage names do
not imply an instrumented path.

## Server forwarding snapshots

Full diagnostic runs sample `GET /diagnostics/media` while generator peers are
still connected. The endpoint is disabled by default; enabling
`MEDIA_DIAGNOSTICS_ENABLED=true` requires `METRICS_TOKEN` of at least 32 bytes.
Requests use the same Bearer token as `/metrics`. Keep this capability private:
authentication does not restrict it to loopback, and a proxy can expose the route.
There is no background poller, and this setting is independent of the operation
recorder. Performance and capture-only runs do not enable it.

Collection uses non-waiting application-lock reads, at most 64 participants,
1,024 producer/consumer entities, 16 RTP streams per entity, eight concurrent
native stats requests and a shared 750 ms native collection deadline. Only one
HTTP collection is admitted at a time, with at least 250 ms between starts.
These are collection bounds, not a hard deadline for HTTP transmission or a
stalled runtime. There are no packet-path callbacks; native stats requests still
consume worker time. An in-flight sample can briefly retain a native handle.

Responses are uncached. Disabled endpoints return 404, invalid authorization
returns 401, busy/rate-limited requests return 429, and draining returns 503.
A 200 response can still have incomplete coverage: inspect `coverage` and each
entity's `status`. Busy registries, entity limits, closed handles, missing stats,
errors and deadlines are not substituted with zero counters.

The runner saves private `server-media-sample-*.json` files and
`server-media-report.json`. Samples near the shared window's start, middle and
end are correlated with generator consumer IDs and SSRCs. Complete coverage
requires at least two valid scheduled samples and two usable counter observations
for each non-short-lived consumer. Starts more than one second late and missed
or incomplete samples remain visible as incomplete coverage. The rollup reports
`mediaDiagnosticCoverageComplete` separately from workload and shutdown results.
Sampling failures must not erase the generator's original failure.

After both owned processes stop, the runner invokes the frozen generator's
offline readers. To correlate retained files without starting a workload:

```sh
./target/debug/load_test report media /absolute/private/load_test_results.json \
  < /absolute/private/media-samples.json
./target/debug/load_test report receiver-stall /absolute/private/load_test_results.json \
  < /absolute/private/media-samples.json
```

`media-samples.json` is the JSON array of retained `server-media-sample-*.json`
objects in observation order. Stdin must close within five seconds and fit in
12 MiB; terminals are refused. Results must be a regular file of at most 32 MiB;
final symlinks, FIFOs and other special files are refused without blocking.
Neither command constructs a runtime or opens network connections. Exit 0 means
`coverage.complete` is true; exit 1 retains incomplete or legacy unsupported
coverage on stdout, and exit 2 means invalid arguments. Output failures exit 1.
The runner passes `--results-unavailable` when workload provenance or timeout
checks rejected the result; the offline reader cannot re-admit that artifact.

Report subprocesses admit only the fixed output schema and vocabulary, with
bounded numbers and hashes. Private RTC fields, identity strings, arbitrary
child output and native error text never enter reports through this boundary.
Sample input, process output and execution time remain bounded. The readers
accept representable Unicode JSON emitted by the typed Rust generator. Numeric
overflow such as `1e400`, an unpaired UTF-16 escape or nesting beyond the JSON
parser's depth limit produces unavailable evidence, including in otherwise
ignored fields. The JavaScript reference can accept those ignored values; these
deliberate refusals are tested separately from parity over supported retained
artifacts. Decimal timings use the correctly rounded float parser. The JSON
parser's arbitrary-precision mode and special object interpretation stay off.

The JavaScript correlators remain the oracle; live collection remains in the
runner. Compare an already-built executable without running a workload:

```sh
LOAD_TEST_REPORT_BINARY="$PWD/target/debug/load_test" \
  node --test load_tests/media-report-parity.test.mjs
```

Use a non-churn workload when complete native correlation is required. The three
scheduled samples cannot reliably observe each short-lived churn session twice;
missing pairs correctly make coverage incomplete even when delivery checks pass.
Increasing entity or recorder limits does not close this sampling gap.
Immutable attempt tags on generator consumers improve attribution; they neither
replace the required native counter pairs nor make historical attempt coverage
available.

The generator can also take an opt-in
[receiver-stall capture](../load_tests/README.md#capture-a-stalled-receiver)
after three complete eligible empty receive seconds. It records local receiver
state, not another SFU sample, and does not satisfy or replace native counter-pair
coverage. Its later observation may already reflect recovery or publisher departure.

Consumer packet/byte counters describe the worker's outbound RTP accounting;
producer counters describe worker intake. Independent producer stats are retained
in the raw snapshots, not summarized by the consumer correlation report.
RTP bytes are packet lengths, not
decoded payload size or total wire bandwidth. The report distinguishes increased,
flat, replaced/reset and unavailable counters from client measurement-window
receipt. Flat or paused counters alone are not a delivery failure. Successful
forwarding alone is not peer receipt, and an empty server snapshot is not workload
coverage. Samples and pause flags are non-atomic lifetime observations; server,
worker and generator clocks have separate origins.

Schema version 2 contains fixed field names, media kind, bounded counters and
process-scoped hashed media references; see the
[typed contract](../src/media/diagnostics.rs). The response includes a public
correlation salt, not a credential. References omit raw media UUIDs, participant
and room IDs, addresses, SDP and native errors. This is pseudonymization, not
anonymization: someone holding generator artifacts can match the media identities
within that server process. Keep samples and generator output private together.

Each stream also includes its native score (0–10) and a nullable `encodingIndex`.
The index is a producer's encoding position, matched by SSRC from cached producer
metadata; consumer rows and unavailable matches use null. A zero score is a
worker observation, not proof of a receiver freeze. The counter request and
cached metadata are separate observations. The reader requires version 2 and validates both fields on every stream.

### Correlate native media warnings

RTP inactivity warnings include the private producer/transport identities,
encoding position, SSRC, worker clock, configured timeout and observed activity,
pause and resume timestamps. The inactivity timer applies to multi-encoding
simulcast producers. It resets the stream score when accepted media stops;
this alone does not establish why the sender stopped or whether a receiver was
using that encoding. Keep the warning's observed/missing flags with its numeric
timestamps. Worker times are monotonic, not UTC.

Unknown-connection warnings describe the packet's apparent protocol family and
whether its UDP tuple matches a recent removal from that worker's listener.
The history is bounded to 256 entries with a 30-second lookup window and is
invalidated when a tuple is registered again. TCP pointer identities are not
reused for historical attribution. A match records prior registration, not
packet authentication or proof of harmless teardown. No address, ICE credential,
SDP or packet body is logged. Repeated warnings are coalesced by fixed protocol
family and history class; a timer reports the additional count after ten seconds,
and orderly listener destruction flushes pending counts.

For two owned clients in a reserved canary room, the browser helper can retain
explicitly enabled private SSRC/counter evidence:

```sh
canary_dir=$(mktemp -d "${TMPDIR:-/tmp}/simplestchat-canary.XXXXXXXX")
mkdir -m 700 "$canary_dir/public" "$canary_dir/private"
BASE_URL=https://YOUR_OWNED_HOST IMPAIRED_ROOM=YOUR_RESERVED_CANARY_ROOM \
  CANARY_MODE=1 IMPAIR_SCRIPT=none IMPAIRED_PROFILES=baseline \
  E2E_ARTIFACTS="$canary_dir/public/direct" \
  CANARY_CORRELATION_FILE="$canary_dir/private/direct.json" \
  node web/e2e/impaired-network.cjs
```

For TURN, use `CANARY_FORCE_RELAY=1` and fresh output paths. Private correlation
requires a baseline-only canary without impairment, creates an exclusive `0600`
file outside `E2E_ARTIFACTS`, and is refused in GitHub Actions. Never upload its
directory or a common parent containing it. Ordinary canary artifacts use local
consumer/layer ordinals and do not contain these stream identities.

Collection is bounded to 40 samples, 16 RTP streams per sample and a 512 KiB file.
Native calls have deadlines and remain busy until they settle, preventing hung
requests from accumulating. Missing RTX identities/counters remain null. Inspect
the independent `privateCorrelation` coverage result; successful media delivery
does not establish complete diagnostic evidence. The optional sampling adds work
and is not a performance benchmark.

Match an inactivity SSRC to the publisher's send stream, not the viewer's rewritten
receive SSRC. Compare the warning with per-layer packet/frame progress and the
separate receive/playback checks. Browser, worker and host clocks have different
origins; retained observation intervals do not provide exact packet timing or
prove a cause. Historical logs without this context cannot be attributed
retroactively.

### Correlate receiver stalls

Full local diagnostic runs also write `receiver-stall-report.json` after the
owned processes stop, including when the workload fails. It connects recorded
receiver-stall triggers to the existing scheduled SFU observations for both
publisher ingress and consumer forwarding without additional native requests.
A full run passes only when the report
is written and available and all three diagnostic coverage checks are complete.
Capture-only rows explicitly mark these reports unrequested. A missing outcome
fails the verdict.

Entries identify the client, connection attempt and consumer by one-based
ordinals, retain the failing delivery interval, and link the receiver capture by
its ordinal in `diagnostics.receiverStalls`. Missing or failed captures stay
explicit. Producer SSRCs can differ from consumer SSRCs; producer deltas compare
all streams only while their SSRC set, transport identity and counters remain
consistent. Missing pairs, resets, replaced transports and partial samples do
not become zero counters or complete evidence.

The report retains at most 128 triggers in client/attempt order and flags excess
triggers as incomplete. `coverage.complete` describes recorded-trigger evidence,
not workload success or continuous health. It is `null` when valid input contains
no recorded triggers, including older artifacts that cannot establish detector
support. Malformed input is unavailable. Valid diagnostic failures retain native
identity/counter evidence but keep both correlation reports incomplete.
The runner requires a persisted report with structurally valid generator evidence
before publishing diagnostic success; it does not require `complete: true` when
no triggers were recorded.

These are identity matches, not measurements at the stall. Trigger times use the
client collector clock; sample boundaries use the runner clock; native counters
keep their server/worker clocks. Do not subtract them to infer before/after ordering
or a cause. Scheduled sampling can miss short sessions and transient faults;
this report does not replace the existing native-coverage or delivery gates.

## Capture send-readiness failures

For an owned generator run with `--diagnostics`, a failed send-readiness wait
records `send-readiness-failed` and attempts one sanitized send-peer RTC snapshot,
bounded to two seconds including lock acquisition. An unrelated receive peer
cannot block or discard that send evidence. The `send-readiness-failure` snapshot
records setup state after the failure, not necessarily state at the exact timeout;
compare its timestamp with `triggerElapsedMs` and the preceding ICE/peer events.
It does not retry setup, replace the original error, or count as normal pre-close
coverage. Disabled diagnostics and successful readiness do not take this snapshot.

## Native bitrate-clamping messages

Earlier media-controller builds could log `start bitrate smaller than min bitrate`
after a transport disconnected. simplestChat sets a 100,000 bps outgoing minimum;
native disconnect handling could reset available bitrate to zero and propose its
30,000 bps fallback as the next starting rate. The controller logged the mismatch,
raised the starting rate to the minimum and continued. This was not a rejected
API request or, by itself, evidence of lost media. The maintained controller now
supplies its starting rate once during initialization; ordinary demand updates
preserve learned estimator state and update only minimum/maximum bounds.

By default, the load generator closes peers without sending `leaveRoom`, exercising the
30-second reconnect grace. Browser explicit leave is a different cleanup path.
Compare the message's timestamp with delivery and transport-state evidence;
appearance during active delivery still needs investigation. Error-only captures
cannot distinguish the individual ICE, DTLS or consumer-close trigger.

Do not change bitrate policy or shorten reconnect grace just to suppress this
message. A configured minimum of zero still uses the native 30,000 bps floor;
lowering today's 100,000 bps minimum changes active congestion-control behavior.
The message's source is the pinned
[constraint clamp](../vendor/mediasoup-sys-0.19.0/deps/libwebrtc/libwebrtc/modules/congestion_controller/goog_cc/goog_cc_network_control.cc).

A zero-minimum experiment eliminated the observed clamp logs but showed lower
received throughput and higher CPU at 100 clients. The default remains unchanged;
see the [load-test findings](performance-results.md#transport-cleanup-experiment--2026-09-14).

## Compare explicit leave with disconnect

Use the local runner in full diagnostic mode, keeping the server binary and
workload identical. Run once with `--departure abrupt` (the default), then in a
new output directory with `--departure explicit-leave`. Neither option is accepted
in performance or capture-only mode. This is a cleanup experiment, not a speed
comparison; using the same binary in both runner positions gives repeated checks.

Use a non-churn scenario for this end-of-workload comparison. Explicit leave sends
`leaveRoom` through the existing signaling connection after the client's session
boundary and pre-close media snapshot, before closing peers. With churn, individual
sessions can end during the shared measurement window. The
write has a two-second deadline; failure fails the workload. A completed write is
not a server acknowledgment. Server-side markers separately establish that the
leave handler returned and that media cleanup ran. Abrupt departure still
exercises the unchanged 30-second reconnect grace.

Full diagnostic runs enable the `simplestchat::lifecycle` DEBUG target from server
startup. It records transport creation, ICE/DTLS changes, transport-handle closure,
grace cleanup, explicit leave and application media cleanup. There are no new
packet callbacks, native media commands or background pollers. These ordinary
log markers are separate from the bounded operation recorder; they do not have
its loss accounting or privacy contract. Raw logs contain UUIDs, and the enabled
legacy INFO messages can contain room-scoped identifiers; keep them private.

The benchmark uses the selected generator's offline lifecycle reader after both
owned processes stop. To reread a completed run without starting a workload:

```sh
./target/release/load_test report lifecycle /absolute/private/server.log \
  --expected-participants 4 < /absolute/private/lifecycle-timeline.json
```

Timeline JSON travels over stdin, with a 64 KiB and five-second input bound;
an inherited pipe that stays open cannot keep the command running. Terminal
input is refused. The reader emits the same coverage JSON and 0/1/2 exit policy
as the operation reader. The benchmark retains its in-memory timeline when
writing the timeline artifact fails, then marks that artifact failure separately.
Calendar validation, nanosecond ordering and the 250 ms tolerance follow the
JavaScript reference. Verify the already-built executable without a workload:

```sh
LOAD_TEST_REPORT_BINARY="$PWD/target/debug/load_test" \
  node --test load_tests/lifecycle-report-parity.test.mjs
```

Read `server-lifecycle-report.json` alongside `lifecycle-timeline.json` and the
delivery report. The timeline retains runner wall-clock anchors and independent
monotonic offsets. The report uses the generator's reported start and configured
ramp-up, warmup and duration to locate the nominal measurement window. It groups
the specific bitrate-clamp message by phase and shows previously observed
transport/cleanup states. Missing boundaries, malformed or truncated input and
missing expected cleanup markers make coverage incomplete.
Phase assignments are approximate cross-process wall-clock comparisons, not a
shared monotonic clock. Treat clock adjustments and lines near boundaries with care.

Native clamp lines have no transport ID: nearby events cannot identify which
transport caused a warning. Worker notifications and Rust callbacks are
asynchronous; log order is not a native call trace. A transport-close callback or
`media_cleanup_finished` marks application handle closure, not worker
acknowledgment. The leave handler can also return successfully for stale
membership without removing it, so inspect actual media cleanup too.

Reports replace participant and transport UUIDs with report-local ordinals.
The reader accepts only private regular files, with limits of 32 MiB, 100,000
lines, 10,000 relevant records and 16 KiB per line. Complete coverage means the
expected instrumented markers were observed: each participant has a receive
transport and completed media/departure markers; each transport has observed
ICE and DTLS readiness plus closure. Readiness remains counted after a later
disconnection. This does not mean every native transition was captured or that
any particular warning caused a delivery failure.

## Metrics and privacy

Prometheus `messages_sent_total` counts completed text sink writes, including
shutdown notifications, not queue acceptance or peer receipt.
`messages_received_total` counts observed WebSocket frames, including control
and rejected frames. Essential control/chat queue rejections have separate
`outbound_queue_full_total` and `outbound_queue_closed_total` counters;
intentional coalescing/dropping of ephemeral media hints is excluded.
All these metric names have the `simplestchat_` prefix.

Closed-queue rejections can occur during normal disconnect cleanup: departure
notifications may target peers whose writers have stopped but whose reconnect
grace memberships remain. Compare counter deltas across workload and cleanup
phases; this counter alone does not establish a service fault or lost chat.

Join/leave counters are narrower than membership lifecycle totals: joins count
direct dispatcher admissions, excluding lobby admission/reconnect; leaves count
explicit dispatcher leaves, excluding implicit or forced departures. Missing
worker/participant snapshots are unknown, not zero; inspect their
`*_snapshot_complete` gauges.

The dedicated diagnostics JSONL uses a fixed-field privacy allowlist:
no message content, account/room identifiers, addresses, credentials or raw SDP.
Ordinary `server.log`, generator snapshots and packet captures have different
contents and can contain identifiers. Keep the entire output directory private;
review artifacts before sharing. There is no automatic upload or retention job.
