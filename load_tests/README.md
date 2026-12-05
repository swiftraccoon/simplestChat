# Media load tests

The optional Rust generator tests SFU forwarding over real ICE/DTLS/SRTP
connections using synthetic Opus/VP8-shaped RTP. It measures signaling and media
delivery, not browser encoding, rendering, or visual quality.

The client negotiates `nack`, `nack pli`, `ccm fir` and transport-wide
congestion control (`transport-cc` feedback with its header extension) in both
directions, so the SFU's uplink and downlink estimators run; the summary's
`bandwidthEstimates` and `clientsWithBandwidthEstimate` count the downlink
estimates the server reported. Both profiles send on fixed timers without
adapting an encoder to those estimates. The default `synthetic` profile offers a
single encoding with no `goog-remb`, `abs-send-time`, simulcast or SVC layers, so
it does not exercise preferred-layer selection. The optional
[`browser` profile](#the-browser-profile) adds three simulcast encodings, DTX and
modeled tile-size layer requests. Neither profile measures real browser encoding,
decoding or visual quality; use browser suites for those paths.
Under packet loss the client's own
ICE and DTLS establishment is fragile (with five percent loss in both
directions on a Linux loopback, several of thirty clients time out or never
receive media while browsers join in about two seconds), so loss runs
describe the generator as much as the server and are kept as evidence, never
as a delivery verdict.

## Build and run

Install the pinned Rust/native dependencies from the
[development setup](../docs/development.md), then run from the repository root:

```bash
export OPENSSL_DIR="$PWD/target/openssl-4.1.1"
export PKG_CONFIG_PATH="$OPENSSL_DIR/lib/pkgconfig"
export OPENSSL_STATIC=1
export AWS_LC_SYS_SYSTEM_DIR="$PWD/target/aws-lc-5.11.0"
export AWS_LC_SYS_STATIC=1
export AWS_LC_SYS_SYSTEM_SKIP_VERSION_CHECK=0
export PIP_CONSTRAINT="$PWD/build/pip-constraints.txt"
cargo build --locked --release -p simplestchat-load-test --bin load_test

./target/release/load_test \
  --server ws://127.0.0.1:3000/ws \
  --clients 4 --ramp-up 2 --warmup 10 --duration 8 \
  --room local-media-check --output-dir results/local-media-check
```

Use an owned test server and a fresh output directory for each run. The generator
joins rooms and sends media; it does not manage the server. Server join limits
still apply: 10 attempts per room/IP and 30 per IP in 60 seconds. For larger runs
and repeated baseline/candidate comparisons, use the
[local benchmark workflow](../docs/performance.md); for the production CPU quota,
cgroup throttling, per-thread attribution and netem impairment inside a Linux
VM, use [`load_test bench podman`](../docs/performance.md#production-shape-and-impaired-networks).

`./target/release/load_test bench local --help` describes the explicit native
comparison entrypoint. It owns the selected loopback servers, generator and
optional header capture, preserves private failure evidence, and admits reports
only after the owned processes and their sinks close. The JavaScript benchmark
modules remain callable policy references for parity tests and existing imports.
Neither the ordinary helper gate nor an offline report command compiles a
generator or starts a benchmark workload.

`./target/release/load_test bench impaired --output /absolute/private/new-run`
owns the fixed four-room guest generator and one Linux loopback netem profile.
It requires an explicitly disposable hosted or ACT Linux runner and exclusive
authority over that interface. Completed generator exits 0 and 1 retain delivery
counters as evidence; abnormal or incomplete runs and unproven cleanup fail.
Measured execution is silent: inspect `impaired-summary.json` (eight numeric
counters) and `impaired-exit.json` in the fresh private output directory.
See [the impairment contract](../docs/performance.md#native-generator-under-impairment)
for defaults, bounds, ownership assumptions and retained shell references.

`./target/release/load_test bench browser-mechanics --output /absolute/private/new-run`
owns a guest-only server and the fixed Chromium baseline/silent-audio journey.
It forces impairment off and never invokes kernel cleanup. Node keeps browser
automation and its BrowserServer owner; Rust captures the strict bounded close
receipt after the Node command retires. `--server-bin` and `--node` select existing
executables. See [the mechanics contract](../docs/performance.md#guest-browser-mechanics-and-dtx)
for supported environment inputs, watchdogs, private evidence and limits.

`./target/release/load_test bench browser-adaptive --output /absolute/private/new-run`
reuses that browser/server owner and one retained Linux netem lease for the six
fixed adaptation phases. Node awaits bounded phase requests over inherited
anonymous duplex stdin; Rust owns each verified transition and final clear.
It requires the explicit disposable Linux/interface authority used by `bench impaired`.
macOS PF remains a shell reference. See
[the adaptive contract](../docs/performance.md#guest-browser-adaptation-under-linux-netem)
for fixed profiles, budgets, private evidence and ownership/runtime limits.

`./target/release/load_test bench browser-tcp --output /absolute/private/new-run`
reuses that owner for the fixed Linux ICE-TCP journey. One live lease blocks only
loopback UDP to/from media port 41100 through a unique tagged chain, verifies
every transition and refuses observed foreign cleanup. It requires explicit
disposable Linux/interface authority and reviewed iptables 1.8.10 output.
See [the TCP contract](../docs/performance.md#guest-browser-ice-tcp-with-scoped-linux-udp-blocking)
for supported backends, four-step dialogue, bounds and unverified runtime limits.

`./target/debug/load_test bench shutdown-smoke --binary /absolute/server` and
`bench diagnostics-smoke --binary /absolute/server` own the complete guest-only
readiness, peer close, room join and graceful drain operation. They retain bounded
private artifacts, use one process/signal owner and require observed group and
stream retirement before reading diagnostics. `--output` selects a fresh absolute
directory. The diagnostics reader runs in process after writer retirement; no
generator subprocess is required. See [the smoke contract](../docs/testing.md#readiness-and-shutdown)
for exact report fields, status/timing corrections, bounds and runtime limits.
Implementation lives in `src/bench/smoke/`; byte-retained JS oracles are test-only.

`./target/debug/load_test bench restart-browser-smoke --binary /absolute/server
--browser chromium --output /absolute/private/new-run` owns the paired guest
servers and one controlled Node/Playwright lifetime. Three fixed phase requests
require first-server retirement before the second starts on the same ports.
The controller joins every admitted transition and starts Node/server cleanup
concurrently on failure. It retains bounded private artifacts, strict browser
observations and independent native retirement facts. Installed Node/Playwright
are caller-trusted; `--node` can select an absolute installed executable. The
75-second active schedule and 100-second cleanup reserve fit the unchanged
three-minute CI step as refusal/fallback bounds, with success still below 120
seconds. See [restart coverage and limits](../docs/testing.md#readiness-and-shutdown)
for status corrections, source measurements and artifact finalization scope.
Implementation lives in `src/bench/restart_browser/`; original JS remains a
byte-retained test oracle. Inert tests do not claim real-browser runtime proof.

The same binary can read stopped server diagnostics without creating a runtime,
joining a room or sending media:

```sh
./target/release/load_test report diagnostics /absolute/private/server-diagnostics.jsonl
```

Exit 0 means complete recorder coverage; exit 1 retains an incomplete JSON
report, and exit 2 means invalid arguments. See the
[reader contract and reference parity check](../docs/diagnostics.md#read-the-results).
The local benchmark invokes this reader through its explicit `--generator`
binary. Ordinary helper checks do not compile a native generator.

Read lifecycle markers with the run's timeline on bounded stdin:

```sh
./target/release/load_test report lifecycle /absolute/private/server.log \
  --expected-participants 4 < /absolute/private/lifecycle-timeline.json
```

This command retains anonymous phase and cleanup evidence, with the same
coverage exit policy. See the
[lifecycle contract and reference parity check](../docs/diagnostics.md#compare-explicit-leave-with-disconnect).

Correlate retained media samples after shutdown with either offline reader:

```sh
./target/release/load_test report media /absolute/private/load_test_results.json \
  < /absolute/private/media-samples.json
./target/release/load_test report receiver-stall /absolute/private/load_test_results.json \
  < /absolute/private/media-samples.json
```

The input is an ordered JSON array of sample objects. These commands start no
runtime or workload; incomplete or unsupported coverage stays available on
stdout with exit 1. See the [bounds, privacy contract and reference parity
check](../docs/diagnostics.md#server-forwarding-snapshots).

The binary also sizes a host and compares compatible calibration reports offline:

```sh
./target/release/load_test capacity suggest --vcpus 8 --memory-gib 16 --port-mbps 1000
./target/release/load_test capacity compare results/capacity.*/calibration.json
```

These commands initialize no runtime or workload. `suggest --env` prints only
environment settings; `--calibration PATH` uses that compatible measured report.
The pure policy and output match the retained Python reference. Explicit
measurements use `load_test capacity run --server-image IMAGE --generator-image IMAGE`;
that command starts owned containers under quotas in a shared isolated loopback
namespace. It preserves ownership and failure evidence, stops verified IDs
before collection and attempts both removals. See [host sizing](../docs/performance.md#sizing-a-host)
for prerequisites and measured-workload limits. The crate's tests compare the
commands with the answers recorded from the Python tool they replaced, and
`tests/capacity_cli.rs` does so for the compiled command. The explicit
`capacity run` command check reuses an already-built executable:

```sh
LOAD_TEST_CAPACITY_BINARY="$PWD/target/release/load_test" node --test load_tests/capacity-run-command.test.mjs
```

### Linux container

Docker host networking reaches your owned local test server; reports are written
to the fresh host directory in `load_test_results_dir`:

```sh
docker build --pull --target loadtest -t simplestchat-loadtest .
load_test_results_dir="$(mktemp -d)"
docker run --rm --network host --user "$(id -u):$(id -g)" \
  --mount "type=bind,src=$load_test_results_dir,dst=/results" \
  simplestchat-loadtest \
  --server ws://127.0.0.1:3000/ws --clients 2 --duration 30
```

## Options

| Option | Meaning/default |
| --- | --- |
| `--clients N` | Logical clients; 5, range 1–10,000 |
| `--duration SECS` | Shared measured interval; 30, range 3–3,600 |
| `--ramp-up SECS`, `--warmup SECS` | Launch ramp and additional warmup; 5 and 10 |
| `--deadline-grace SECS` | Watchdog allowance after measurement; 30 |
| `--server URL` | Signaling endpoint; `ws://localhost:3000/ws` |
| `--room ID`, `--rooms N` | Room prefix and round-robin room count; `load-test-room`, 1 |
| `--mode MODE` | Publisher preset: `conference` (100%), `webinar` (1%), `panel` (10%), `classroom` (20%) |
| `--publish-ratio RATIO` | Publisher fraction; 1.0, at least one publisher overall |
| `--source-addresses N` | Bind each client's signaling socket to its own loopback address (127.0.1.2 onward, wrapping after N) so per-address join limits see distinct viewers; 0 (off). Needs a literal `ws://` IPv4 server; Linux binds 127/8 as is, macOS needs `lo0` aliases |
| `--max-audio N`, `--max-video N` | Consumer caps per client; 4 each |
| `--subscription-plan MODE` | Discovery-order `fifo` (default), balanced `ring-v1`, or concentrated `hotspot-v1` |
| `--subscription-seed N` | Required for fixed graphs; unsigned 32-bit integer, held constant across comparisons |
| `--churn-rate N` | Select `min(clients, floor(N × duration))` clients to repeatedly join; 0. Refused with `--profile browser`, whose grid models rooms that only fill |
| `--audio-only`, `--video-only` | Generate only the selected media kind |
| `--chat-interval-ms MS` | Optional public text message per media client every 1,000–600,000 ms, staggered within each room; disabled by default. Restricted to owned loopback servers, stable clients and at most five messages/s per room |
| `--quality PRESET`, `--fps FPS` | `480p`/`720p`/`1080p`, 15/30/60 fps; defaults 480p/30 (synthetic profile only) |
| `--profile NAME` | `synthetic` (default: fixed single-encoding streams) or `browser` (modeled browser media and subscriptions; see below). Historical reports must be interpreted using their recorded profile. |
| `--receive-mode balanced\|data-saver\|audio-only` | Browser incoming-video choice; balanced receives up to nine videos, data saver four at the lowest layer, audio only none. This does not change what clients publish. |
| `--accounts-file PATH` | Opt-in authenticated cohort: private regular JSON file, Unix mode `0600`, one distinct `{email, password, accountId}` record per client. Restricted to an owned loopback browser-profile room with chat, explicit leave, no churn and at least twenty measured minutes. |
| `--capture 720p\|1080p` | Browser camera; 720p (100/300/900 kbit/s layers), 1080p raises the top layer to 2.5 Mbit/s |
| `--speakers N` | Browser talkers per room at a time, rotating every 10 s; 1 |
| `--viewport-width PX`, `--pixel-ratio F`, `--layout classic\|modern` | The screen each browser viewer has, which decides the simulcast layer it asks for; 1440, 2, classic |
| `--output-dir PATH` | JSON report directory; current directory |
| `--diagnostics` | Bounded RTC snapshots and lifecycle events; off |
| `--run-label LABEL` | Run identifier |
| `--server-revision SHA`, `--generator-revision SHA` | Source revision labels |

Publishers are selected before room assignment; low ratios can leave rooms with
no publisher. Churn selects a population, not an exact arrival rate: sessions last
5–30 seconds, followed by a two-second reconnect cooldown.
The first session is held through the initial measured cohort when needed.
Positive churn rates that select zero clients are rejected. Use a long enough
measurement interval for the selected clients to complete another measured join;
short runs cannot establish churn coverage.
Each iteration performs a fresh room join with new media transports; it does not
exercise credential-based signaling reconnection. With abrupt departure, the old
membership can remain in reconnect grace while the new session joins.

By default, existing and newly announced producers share bounded audio/video
FIFO queues. Starting immediately, each 100 ms dispatch tick inspects at most
two items in total. Known owned-retired producers are skipped before requesting
a consumer; already requested slots stay occupied until the server's
`ProducerClosed` notification frees capacity. Discovery deduplication retains at
most 20,000 identities and fails the run on overflow. This scheduling does not
change consumer caps, coverage thresholds, keyframe cadence, or session lengths.

### The browser profile

For rooms of thirty continuously speaking microphone publishers, use
`--profile browser --audio-only --speakers 30 --clients 30 --rooms 1`.
Every participant receives all twenty-nine remote audio streams. To exercise
text on those same connections, add `--chat-interval-ms 30000 --duration 60`:
each participant sends a 128-byte public message approximately every thirty
seconds, with phases spread evenly across the room (one message/s per full
thirty-person room). The last two seconds of the shared measurement window
allow acknowledgements and fanout to drain; new chat sends stop before that
period. Missed slots never produce catch-up bursts and missing planned sends
fail the run.

The optional `chat` summary verifies every scheduled send, matching sender,
content and server message ID in its acknowledgement, and one delivery to
every other participant in the room. Duplicates, unexpected identities,
missing acknowledgements or deliveries, and acknowledgement/delivery latency
over two seconds fail the run. Exact latency histograms appear under
`signalingLatencies.operations.chat_ack` and `chat_delivery`. Delivery evidence
is bounded to one million expected events; invalid rate, duration, churn or
inventory combinations fail before connections open. Without `--accounts-file`,
these checks exercise guest signaling and synthetic RTP. The authenticated
hosted workload below adds account sessions and persisted chat; neither workload
establishes rendered chat responsiveness or decoded speech quality.

Browser-profile audio-only runs with multiple speakers covering every publisher
also require each consumer to receive at least 95% of the expected 50 packets/s
over its complete eligible seconds. Partial setup/departure seconds are excluded
using the existing stable-delivery interval. `continuousAudio` records the
expected and received counts, ratio and verdict for every consumer; missing
evidence fails. This check supplements subscription ownership, sustained-media
and publisher offered-load checks. Historical single-speaker and video-profile
verdicts are unchanged; generator throttling and scheduling delay still require
separate inspection before interpreting a failure as server capacity.

`--profile browser` models the following browser settings to make synthetic
forwarding workloads more representative. Its capacity figures apply to the
recorded host and workload; they still need validation with real clients:

- **Camera**: three simulcast layers as `web/src/media.ts` publishes them
  (a quarter, half and full capture size at 100, 300 and 900 kbit/s), each on
  its own SSRC. webrtc-rs sends only the first encoding of a track unless all
  have RIDs, so each layer rides its own video transceiver; the server still
  sees one producer with three encodings, as it does for a browser.
- **Keyframes**: timed as Chrome's VP8 encoder times them. A request for any
  layer brings a keyframe on all three (per-layer requests need the
  `x-google-per-layer-pli` format parameter, which mediasoup does not
  negotiate), at most one every 300 ms (`EncoderRtcpFeedback`), and nothing
  periodic before libwebrtc's 3,000-frame `keyFrameInterval`. A joining viewer
  therefore waits for a requested keyframe, as it would behind a browser.
- **Microphone**: Opus at 32 kbit/s while speaking and DTX otherwise (one
  frame per 400 ms, the web client's `opusDtx`), with `--speakers` talkers per
  room rotating every 10 s.
- **Subscriptions**: all remote microphones, plus up to nine camera videos in
  the default `--receive-mode balanced`, four in `data-saver`, or none in
  `audio-only`. Receiving audio only still publishes the configured camera;
  `--audio-only` instead changes the published media. Static room demand must
  fit the server's shared 64-consumer default: 30 camera/microphone publishers
  need 29 audio plus nine video consumers each; 56 balanced publishers fit
  exactly, while 57 are refused before startup. The mode and effective caps
  are recorded in the run configuration. Explicit `--max-audio` and
  `--max-video` overrides describe a custom subscription workload and must stay
  identical across comparisons.
- **Layers**: each time a batch of consumers is resumed, the client approximates
  tile widths using the earlier count-based desktop grid: its own tile when it
  publishes and one per remote participant whose media it consumes. It asks for
  the layer the tile-size cap would
  (`web/src/layer-cap.ts`), re-evaluating earlier tiles with the same
  hysteresis; data saver always requests the lowest layer. This model does not
  include the browser's aspect-aware row fitting or available stage height.
  A modeled webinar viewer sees one large presenter
  tile and asks for the top layer. A modeled 1440 px laptop at 2x in the classic layout gives a fresh tile the
  top layer with up to four tiles and the middle layer beyond, but a tile that
  appeared while the grid was smaller keeps the top layer in a room of five (it
  steps down only below 85 % of the lower layer), so early arrivals cost the
  server more than a late joiner does. `web/tests/layer-cap-cases.json` holds
  the generator's port of the cap and the web client's to the same answers.
- **Bandwidth probes**: the receiver counts mediasoup's probe packets (SSRC
  1234) in transport-wide feedback, as Chrome does, so the server's estimate
  can climb to its cap and layer allocation behaves as it does for browsers.

The video budget models a static, foreground camera room with eligible visible
tiles; it does not simulate visibility changes, hiding, picture-in-picture, pins,
or screen-share priority. Not modelled: the audio-level header extension
(speaking highlights), VP8 temporal layers (encodings are L1T1), screen sharing,
aspect-aware or height-constrained rows, mobile layouts, or device-specific
capture and encoding behavior. The shared receive-policy fixtures bind the video
budgets to the shipped client; they do not establish browser decoding or a new
measured capacity ceiling.

### Authenticated hosted room

The manual **Performance** workflow's `only=account-room` runs
`./target/release/load_test bench account-room` on hosted Linux
with a disposable PostgreSQL database. It registers thirty accounts through HTTP,
creates one saved registered-only room, enables seven-day public chat retention,
and measures twenty minutes after a sixty-second ramp and thirty-second warmup.
Each client publishes synthetic camera/microphone RTP, receives twenty-nine
microphones and up to nine camera videos, and sends staggered public chat every
thirty seconds. Production limits stay unchanged; the disposable helper uses its
documented registration/auth budgets. This is one operating point on shared
hosted resources.

The private cohort file is at most 256 KiB; credentials, tokens and refresh
cookies are excluded from reports. Clients log in, obtain one-use WebSocket
tickets and verify that room admission retains the account identity. HTTP refresh
rotates the cookie and renews authentication on the same socket. Success requires
a confirmed socket renewal, the same session, and observation at least sixty
seconds beyond the original access token's unmodified fifteen-minute expiry.
The harness removes private credentials and its private generator log during
cleanup. Default runs continue to use guests.

Summary `authentication` has one entry per account: `accountId`, `passed`,
`originalExpiryCrossed`, numeric Unix-second `originalExpiresAt` and
`latestExpiresAt`, and numeric counts `httpRefreshes`, `socketRenewals`,
`deferredRenewals` and `failures`. `refreshLatenciesMs` and `renewalLatenciesMs`
are arrays of milliseconds. Missing completion evidence or a nonzero failure
count fails the run. `chat_inventory.json` lists observed server message IDs,
sender account IDs, client message IDs and content SHA-256 hashes. The harness
compares that inventory with retained database rows and the complete sender
cohort after explicit departure.

The uploaded `account-room-report.json` combines generator, authentication,
resource and retention verdicts; the artifact also retains the bounded summaries,
resource samples, message inventory and independent server shutdown receipt.
Synthetic RTP validates forwarding and delivery, while the browser profile models
receive choices; this experiment does not run thirty browser encoders/decoders
or establish a production capacity ceiling.

### Fixed subscription graphs

Add `--subscription-plan ring-v1 --subscription-seed 17` to select the same
publisher/kind edges across runs, independent of discovery order and server IDs.
Fixed graphs require an owned loopback server, all clients publishing, no churn,
at most 400 clients, and caps of at most 16 subscriptions per kind. Targets stay
within each room and are capped by its available peers.

Planned targets enter the existing paced queues in canonical per-kind order.
A missing peer is never replaced by another publisher. Keep the seed, room
assignment, media kinds and caps fixed for comparisons. FIFO is the default at
launch. Every summary must name its mode in `run.configuration.subscriptionPlan`.
For FIFO, the graph payload and seed are null.
The ring balances publisher fan-out and may wait for later arrivals during ramp-up.
Use `hotspot-v1` instead to concentrate load on early publishers. Its per-room hub
pool is the first `max(audio cap, video cap) + 1` clients in numeric launch order,
ranked by the seed. Each subscriber takes the first capped hubs excluding itself.
At 100 clients/four rooms/default caps, four publishers per room each serve 24
subscribers per kind, while a fifth serves four; there are still 800 subscriptions.
The same exact-delivery checks apply. Neither fixed mode replaces churn testing,
and different graph modes must not be treated as equivalent comparisons.

## What constitutes success

All clients share a measurement interval beginning after `ramp-up + warmup`.
Late setup does not extend it; non-churning clients that miss warmup fail.

A pass requires successful tasks and media operations, expected capped consumer
creation, and measured publisher RTP. Each eligible connection attempt must
validate delivery from distinct stable (non-churning) publishers in its room,
separately for audio and video up to the configured caps. Publisher attempts
must also queue RTP during their own part of the shared measurement window.
Evidence ends at the planned deadline even if setup or cleanup runs late.

Expectations and the session deadline are fixed before connection setup. In FIFO
mode, attempt eligibility excludes the first three seconds, intersects the
shared window, and counts complete seconds only. Delayed setup cannot shorten
that planned interval or turn missing media into a skip. An admitted attempt
with no planned eligible seconds is a skipped short tail; failed setup still
fails. A five-second session with slow setup can therefore honestly fail coverage.

FIFO consumer checks remain in place, including streams from churning
publishers: after their subscription/publication settling allowance, eligible
buckets allow no more than two consecutive empty seconds. Owned publisher or
client departure ends eligibility; unexpected producer closure fails the run.
These checks do not prove complete dynamic-publisher fan-out. Dynamic streams
occupying consumer caps can prevent the stable-peer proof; inspect the evidence
before treating incomplete scoped coverage as an application regression.

Every selected churner must complete an eligible, admitted, passing second or
later attempt with a nonzero stable receiver expectation. All-churn populations,
rooms without a stable counterpart, and zero effective consumer caps cannot
establish measured churn. Earlier successful attempts cannot cover a later
attempt's missing delivery.

For either fixed graph, every planned publisher/kind edge must have exactly one consumer
with packets in every complete second of the shared measurement window. Both
publisher and consumer lifetimes must cover that entire window. Late setup,
early closure, missing peers, unknown ownership, duplicate or extra edges fail;
there is no settling allowance or short-lived skip that can reduce this proof.

Each publisher attempt must also queue at least 90 percent of the generator's
nominal packet rate (audio 50/s plus the preset's video rate, 123/s at 480p30)
multiplied by its eligible seconds. The offered load is deterministic, so a
deficit means the generator skipped send ticks, and the run fails rather than
reporting the shortfall as lower server throughput. Requested keyframes only add
packets; the per-client `keyframesGenerated` and `keyframesRequested` counts show
how much.

Every setup request (join, capabilities, transports, produce) is bounded by the
attempt's session deadline. One unanswered reply fails that attempt and the run
still writes a complete report; it no longer wedges every other client until the
watchdog discards their evidence.

Accept a run only when the process exits successfully, `run.completed` and
`run.passed` are true, and no `load_test_timeout.json` exists. Watchdog expiry
exits 124; a run whose deadline passed before its results were written records
`run.completed: false` with the reason, and the marker is written from the main
thread as well. Incomplete reports and output errors are failures.

## Reports and metric definitions

`load_test_results.json` holds per-client attempts, errors, counters, and consumer
packet buckets. `load_test_summary.json` aggregates them (`schemaVersion: 2`):

- Local, Podman and impaired benchmarks require the generator's lifetime
  connection, delivery, keyframe, bandwidth estimate and diagnostic failure
  counters. The generator writes zero for a counter with no observations.
  A missing counter makes the summary incomplete.
- `connectionAttempts` counts all attempts. Connection-time percentiles measure
  room admission from each successful WebSocket attempt, not ICE/DTLS readiness.
- Per-client `connectionAttempts[].coverage` records planned eligible seconds,
  expected/validated stable publishers by kind, queued packets, pass/short-tail
  status, and failure reasons.
- Summary `attemptCoverage` version 1 has scope `stable-publishers`, attempt
  outcomes, and requested/validated churner counts. It is additive to summary
  schema 2; older artifacts without it or per-attempt coverage are unavailable
  evidence for this guarantee, not successful coverage.
- Planned runs add summary `subscriptionPlan` with the version, seed, SHA-256
  graph identity and ordered per-client targets. Per-attempt
  `coverage.plannedSubscriptions` records those targets, realized
  publisher/producer/consumer mappings, and the exact-graph pass result.
- Account-cohort runs add `authentication` and `chat_inventory.json`, described
  under [Authenticated hosted room](#authenticated-hosted-room). Authentication
  failure counts are numbers, distinct from the run's `failureReasons` array.
- `sendMediaReady` / `receiveMediaReady`: peer `Connected` timing for each attempt.
- `signalingLatencies.operations`: P50/P95/P99 from merged exact millisecond
  histograms, not averages of client percentiles.
- `measurement`: counters for the shared interval. `packetsQueued` means the
  local writer accepted RTP; `packetsReceived` counts actual incoming RTP.
  `bytesQueued` includes RTP headers; `bytesReceived` counts payload only.
- `validatedConsumers`, `failedConsumers`, `skippedShortLivedConsumers`: delivery
  coverage; inspect per-consumer `packetsBySecond` for stalls.
- Per-client `consumerDelivery[].attempt` is the immutable one-based connection
  attempt; `isAudio` identifies its media kind. Older artifacts may omit both.
- `keyframesGenerated` / `keyframesRequested`: lifetime counts per client and in
  the summary. At the default synthetic 480p/30 setting, a requested keyframe is
  19 packets in place of 4, so a build
  that requests more repair raises the offered packet rate; compare these
  alongside `measurement.packetsReceived`. A browser-profile camera counts one
  keyframe per layer.
- `consumerDelivery[].firstPacketMs` and the summary's `videoStart`: from the
  client's resume request to the consumer's first packet, ramp included. A new
  video consumer waits for a keyframe before forwarding. This interval includes
  signaling, scheduling and first-packet delivery; it does not isolate encoder
  keyframe latency or browser decoding.
- The per-client validated-consumer floor counts stable (non-churning)
  publishers in the client's room only, matching the coverage contract above.
- `run`: completion, failures, timestamps, workload configuration, revision
  labels, and generator binary hash.

Use `measurement.*`, not lifetime counters, for throughput comparisons. Queued
counts are not confirmed network egress, and byte counts are not wire bandwidth.
Consumer caps and publisher lifetimes also mean received/queued ratios are not
packet-loss percentages. These checks establish delivery liveness, not capacity.

## Diagnosing missing media

Add `--diagnostics` to a small correctness run. Per-client `diagnostics` includes
consumer creation, SDP installation, resume acknowledgments, connection changes,
first RTP, and pre-close RTC snapshots with SSRC/MID mappings and candidate ports.
Missing snapshots or capture limits fail the run (`diagnosticFailures` in the
summary). Diagnostic counters are lifetime observations, not measurement-window
throughput; `elapsedMs` is relative to collector creation before the launch ramp.

Diagnostic JSON omits raw SDP, candidate IPs, ICE credentials, and fingerprints.
Debug logs can contain them; keep those private. For receive-path warnings, use
`RUST_LOG=error,rtc::peer_connection::handler=warn`. Instrumented runs are for
diagnosis, not performance comparisons. The local benchmark workflow also offers
`--diagnostic-detail capture-only` for packet capture without client diagnostics.

Full local benchmark diagnostic runs also save bounded native server samples in
`server-media-sample-*.json` and correlate worker RTP counters with client receipt
in `server-media-report.json`. Matching uses process-scoped hashed media references
and SSRCs; missing samples or unmatched streams are unknown, not zero. Native
forwarding counters do not establish client receipt. See
[server forwarding snapshots](../docs/diagnostics.md#server-forwarding-snapshots)
for limits, coverage gates and counter definitions.

### A handshake that fails after one lost datagram

The client DTLS implementation (`rtc-dtls` 0.20) cancels its retransmission
timer whenever a handshake packet arrives and only re-arms it after it sends a
flight. mediasoup retransmits its server flight 100 ms after the client's reply
went unanswered, so when the client's final flight is lost the server's
retransmissions keep the client's timer cancelled and the client never resends:
the server gives up after about 37 s and the client reports
`Timed out waiting for media ICE/DTLS`. Browsers retransmit and recover from
the same loss in about a second, so a small number of such failures under a
load that drops inbound datagrams overstates what browsers would see. The
benchmark's `--capture-handshakes true` shows the pattern (one client flight,
the server's flight repeated at doubling intervals) and records the kernel's
receive-queue drops that cause it.

### Capture a stalled receiver

With `--diagnostics`, the generator checks existing receive buckets once per
completed measurement second. The first live consumer with three latest complete,
eligible empty seconds triggers at most one receive-peer RTC capture attempt per
connection attempt. The detector uses the delivery check's settling,
publisher-lifetime and session-deadline rules; it does not change whether delivery passes.

Successful captures appear in `diagnostics.receiverStalls`, separate from the
128 pre-close snapshot slots. Each entry identifies the attempt and a `trigger`
with a one-based `consumerOrdinal` into the full `consumerDelivery` array, SSRC,
media kind, and end-exclusive `[beginBucket, endBucket)` range relative to the
shared measurement start. `details.triggerElapsedMs` marks the trigger;
the entry's `elapsedMs` marks capture completion, both on the collector clock.

The run admits at most eight captures, with two concurrent and no waiting queue
or retries. Each has a two-second timeout, including session-lock acquisition,
clipped to the session deadline. Entries exceeding 256 KiB of compact serialized
JSON are rejected; pretty-printed artifacts can be larger. The
`receiver-stall-capture` event records `captured`, `busy`, `budget_exhausted`,
`timed_out`, `attempt_ended`, `unavailable`, `snapshot_rejected`, or `cancelled`.
Any non-captured outcome fails diagnostics without concealing the delivery gap.

These are sanitized local receiver observations, not additional server samples.
Media can recover or its publisher can depart before capture completes. Use the
bucket range to locate the gap; do not treat the snapshot as simultaneous evidence
or a root cause. Missing subscriptions, partial seconds, and gaps outside the
latest three complete eligible buckets are not captured. Monitoring excludes
observations at or after session/window end, so a final gap can fail delivery
without a capture. An absent `receiverStalls` field, including in older artifacts,
does not establish continuous receive-path health.

Full local benchmark diagnostics also write
[`receiver-stall-report.json`](../docs/diagnostics.md#correlate-receiver-stalls),
matching recorded triggers to retained SFU producer and consumer observations.
Failed captures remain visible; these scheduled snapshots are not observations
taken at the trigger and cannot establish its cause.

### Locate the last confirmed receive milestone

Inspect each client and connection attempt separately; a working publisher does
not establish a working receive path for every subscriber.

| Evidence | What it establishes |
| --- | --- |
| Receive peer `connected` | Local ICE/DTLS readiness, not RTP delivery |
| `consumer-created`, `renegotiation-applied`, `resume-requested`, `resume-ack` | Subscription setup milestones; an acknowledgment is not a received packet |
| `track-first-rtp` | The track reader observed RTP for that SSRC, not browser decoding |
| Consumer `packetsBySecond` | Delivery during eligible measurement seconds, including sustained gaps |

Match consumer IDs within an attempt, then use SSRC mappings to locate first RTP.
The SDP event describes a batch, not individual consumers. Compare elapsed times
only within the same collector; server operation clocks are independent.
The default synthetic profile keeps a periodic keyframe every five seconds of generated frames
and responds to PLI/FIR on scheduled frames, with additional keyframes spaced by
at least one second of generated frames after the preceding keyframe. The
browser profile instead uses a 3,000-frame periodic interval and 300 ms request
cooldown shared across its three layers. Diagnostic
`keyframe-requested` marks a newly pending request; repeated requests coalesce.
`video-keyframe-queued` records the frame index, RTP timestamp, SSRC and whether a
request was satisfied, only after all frame packets enter the local writer.
Neither event confirms egress or decoding. Added keyframes change synthetic
traffic; use the same generator for comparisons. Resume-to-first-video timing
is not a browser startup benchmark.
Feedback and writer callbacks can run concurrently; event ordering alone cannot
pair a request with a frame. Use the SSRC and the frame's `requested` flag.

Transport/candidate-pair bytes include control traffic. Zero remote RTP-report
counters alone do not prove missing forwarding; check local inbound RTP and
application receipt. A pre-close lifetime snapshot cannot locate a transient
stall in time. If every stream fails for one client while those same producers
reach other clients, investigate that receiver's path without assuming whether
the fault is server egress, transport processing, or track delivery.

For cleanup diagnosis, the local runner's full diagnostic mode accepts
`--departure abrupt` (default) or `--departure explicit-leave`. The latter sends
`leaveRoom` after each session boundary and before peer closure; churn can end
sessions inside the shared measurement window. It does not change normal
performance runs. Check the server-side lifecycle report, not just write success.
See [departure comparison and evidence limits](../docs/diagnostics.md#compare-explicit-leave-with-disconnect).

## Development

With the same build environment:

```bash
cargo test --locked -p simplestchat-load-test -- --test-threads=1
```

Tests cover metrics, reconnect timing, delivery checks, cleanup, incremental
receive renegotiation, and diagnostic filtering. Native loopback tests also force
ICE to start DTLS before signaling supplies the remote fingerprint and verify
both transport directions reach native DTLS `Connected`. They also check that
invalid parameters remain retryable and that an accepted connect is idempotent
even before ICE starts. A paused-consumer fixture verifies one bounded stall
capture, resumed RTP, preservation of the original failing gap, and independent
pre-close evidence. See
[client internals](src/README.md) for maintenance notes.
