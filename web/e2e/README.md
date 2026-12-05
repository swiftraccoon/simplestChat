# Browser integration tests

The Playwright suite creates accounts and rooms. Use a disposable local
database and server.

## Install and run

Complete [development setup](../../docs/development.md), then start the
[disposable PostgreSQL cluster](../../docs/testing.md#disposable-postgresql-and-browser-tests).
Keep its `DATABASE_URL` and `DISPOSABLE_TEST_DATABASE=1` exports in the same shell.
From the repository root:

```sh
cargo build --locked --bin simplestChat
npm --prefix web ci --ignore-scripts
npm --prefix web run build
npm --prefix web/e2e ci --ignore-scripts
npm --prefix web/e2e run install:browser
cargo run -q -p xtask -- test-server npm --prefix web/e2e test
```

On Linux, install system dependencies with
`npm --prefix web/e2e exec -- playwright install --with-deps chromium`.
Playwright is test-only, excluded from the application bundle and production image.

The helper migrates the database, enables registration, waits for API readiness,
and stops the server afterward. It refuses occupied ports and non-test databases.
`server-shutdown.json` records the owned child's wait status and requested signals;
forced termination, nonzero exit or missing shutdown evidence fails the command.
Do not rebuild `web/dist` during tests.

Defaults and overrides:

| Setting              | Default                                               |
| -------------------- | ----------------------------------------------------- |
| `TEST_SERVER_PORT`   | HTTP `3119`, loopback only                            |
| `TEST_MEDIA_PORT`    | UDP `41010`, one media worker                         |
| `TEST_SERVER_BINARY` | `target/debug/simplestChat`; use an absolute override |
| `TEST_ANNOUNCE_IP`   | `127.0.0.1`; optional interface-owned IPv4            |

The helper exports `BASE_URL`, `COMMUNITY_E2E=1` and `TEST_DATABASE_URL`.
`cargo run -q -p xtask -- test-server true` checks migration/startup only. To use an
already-running disposable loopback server:

```sh
COMMUNITY_E2E=1 BASE_URL=http://127.0.0.1:3119 npm --prefix web/e2e test
```

`PLAYWRIGHT_MODULE` and `PLAYWRIGHT_BROWSERS_PATH` support isolated tool/browser
installations.

Community startup and invitation navigation wait for `DOMContentLoaded`, then
at most ten seconds for the initialized conversation toolbar, loaded account
capabilities and a connected signaling socket after authentication restoration.
Background directory/account requests do not delay this readiness check. Startup
does not reload the page to retry; page errors and all later interaction, auth
and real-media assertions still fail the run.

## Runner and artifacts

Maintained suite commands dispatch the pinned `@playwright/test` runner. The
runner fixture owns each BrowserServer, including connection failures, and
requires observed clean shutdown. Rust `xtask test-env` continues to own the
backend. Account, media and stress projects group the maintained CI suites;
community remains one ordered journey with named steps. Importing a suite exposes
its `run()` API without starting a browser or listener.

The explicit macOS `WEBKIT_TEST_NETWORK=1` fixture uses an in-process launch:
its audited page-initialization hook cannot operate through a remote connection.
The adapter requires the exact Playwright 1.64.0 module, in-process connection,
WebKit implementation and actual `ChildProcess`, then retains that process's
native close/kill methods for the same observed-exit checks. Unexpected shapes
fail before any page or network work. Lifecycle evidence records
`in-process-webkit-test-network`; other launches use the public BrowserServer path.

```sh
npm --prefix web/e2e run test:runner -- --list
E2E_BROWSER=firefox npm --prefix web/e2e run test:layout
E2E_BROWSER=chromium npm --prefix web/e2e run test:resilience
```

Set `E2E_ARTIFACTS` to a private output directory and optionally `E2E_RETRIES` to
0, 1 or 2 (default 0). Each test attempt retains its own owned-browser receipt
and existing redacted suite evidence. The safe reporter writes JSON, HTML and a
step timeline containing fixed labels, status and timings. Raw Playwright traces,
videos and automatic screenshots stay disabled because they can include account
credentials, message content and network parameters. Suite-specific screenshots
keep their existing masking and fixture-data rules. Scheduled soak, canary and
investigative performance drivers keep their standalone measurement lifetimes.
See [runner commands and limits](../../docs/testing.md#browser-runner).

## Account, navigation, chat and media continuity

The following opt-in fixtures require the same owned loopback services and
rebuilt assets. `auth-cross-tab.cjs` intercepts account APIs and signaling to test
native shared cookies, BroadcastChannel/storage fallback and history in two tabs.
It does not validate backend authentication.

The auth fixture also checks startup cookie restoration: a controlled `503`
shows an unconfirmed sign-in with explicit **Retry saved sign-in**, a pending retry
cannot be duplicated, and a successful retry restores the account without a reload or
password submission. A final `401` establishes guest state. An older restoration
response cannot replace a newer interactive sign-in. These are browser UI and
request-ownership checks with intercepted responses, not proof of backend
refresh-cookie rotation or identity validation.

`room-control-confirmation.cjs` uses controlled replies to check pending controls,
retained failed edits, and
retired dialog ownership across room changes. `media-continuity.cjs` uses native
WebRTC for camera off/on, explicit incoming-subscription repair, and signaling
reconnect; Chromium also exercises page freeze/resume. Controlled lifecycle
hints cover hidden/visible/pageshow transitions and online/devicechange bursts:
paused playback resumes with the viewer's mute/volume choices intact, a missing
selected speaker is reported without selecting another, and leaving cancels
recovery. Browser request emulation also exercises a temporary offline interval
followed by native WebSocket/session recovery and decoded video. This does not
prove Wi-Fi/cellular handoff, an actual UDP outage, or OS lock/unlock behavior.
Output chooser, hardware
lists and display-capture outcomes use controlled browser API fixtures. Physical
hardware, OS sleep, real picker permissions and actual speaker sound remain
manual checks.

Before its media transport scenarios, `media-continuity.cjs` conceals input
devices until each explicit **Test camera** or **Test microphone** action opens
the native fake device. It verifies immediate list refresh without a
`devicechange` event, capture of only the requested kind, private preview cleanup
on Stop/Close, and no broadcast or capture from joining, opening Settings or
saving while devices are off. A controlled `NotReadableError` rejects preferred
camera quality during preview and camera off/on; the retry must drop only quality
constraints, open native fake capture, refresh device names and restore decoded
video. These fixtures cover the retry and permission-driven UI, not an operating
system permission prompt or a physical camera's supported formats.

Suites reach settings through `settings-sheet.cjs` (`sheetScreen` climbs to the
sheet's list, switches segment when needed and opens one screen; `closeSheet`
closes from the header). The community suite's `pwa-checks.cjs` helper covers Account notification
enable/disable, permission requested only from the button gesture, opening the
fixed Messages destination, and the served install manifest. Its push provider,
subscription and permission APIs are controlled fixtures; it does not prove OS
notification delivery. Source tests separately execute the service worker's
generic notification/click behavior and verify that it has no fetch/cache handler.
Physical iOS/Android installation, lock-screen delivery and notification clicks
remain manual device checks.

The community suite also exercises accepted contacts before either account joins
a room, favorites and notification preferences across separate signed-in browser
contexts, and muted PM delivery without suppressing unread messages.
Its saved-PM recovery check forwards a real POST to the disposable backend, then
withholds the committed response. Closing/reopening and reloading preserve the
unconfirmed attempt without an automatic POST. An explicit **Retry unconfirmed
send** repeats its original ID and payload, preserves a separate new draft, and
must leave one database row and one saved-history entry. Response loss is
controlled; persistence and receipt deduplication use the actual backend.
`attachment-checks.cjs` uploads real bytes through paste, drop and the file input
and retries a controlled upload failure. It checks a signed-in recipient's PNG
preview and download headers, verifies that an unrelated account cannot retrieve
a private file, and checks that a guest sees only the room message text both live
and after rejoining. Removing the message invalidates its existing file grant.
The small-viewport file input check uses desktop Chromium; native mobile pickers
and operating-system clipboard behavior remain manual checks. Ordinary signaling
reconnect checks preserve native track identity. The explicit **Hide for me** /
**Restore broadcast** scenario permits replacing the incoming video consumer,
while requiring unchanged peers, sender tracks, audio and capture state plus
renewed video decoding.

```sh
AUTH_CROSS_TAB_E2E=1 E2E_BROWSER=firefox \
  cargo run -q -p xtask -- test-server node web/e2e/auth-cross-tab.cjs
ROOM_CONTROL_E2E=1 E2E_BROWSER=firefox \
  cargo run -q -p xtask -- test-server node web/e2e/room-control-confirmation.cjs
MEDIA_CONTINUITY_E2E=1 E2E_BROWSER=chromium \
  TEST_ANNOUNCE_IP="$(cargo run -q -p xtask -- media-ip)" \
  cargo run -q -p xtask -- test-server node web/e2e/media-continuity.cjs
CHAT_RETRY_E2E=1 \
  cargo run -q -p xtask -- test-server node web/e2e/chat-retry.cjs
```

Native Firefox media requires an owned non-loopback IPv4 candidate in this
fixture; enabling its loopback preference alone does not establish connectivity.
The address helper reads the default route and assigned host interfaces on Linux
or macOS and fails on missing or ambiguous routes. HTTP and PostgreSQL still use
loopback. Failed media reports include bounded transport states, camera state and
numeric receive-frame observations, without raw addresses, SDP or device IDs.

The chat fixture selectively withholds an owned message or its acknowledgement,
then verifies reconciliation against the native server. Recipient wire-message
counts verify that DOM deduplication is not hiding a repeated delivery. These
fixtures retain bounded results, never credentials or private message transcripts.
They do not run against production.

## Live account navigation and readable screen sharing

The community scenario checks account updates before joining a room, cross-device
privacy and notification changes, and inbox updates through the authenticated
account stream. `app-navigation-checks.cjs` exercises Back/Forward, cold account
links and deferred call-engine recovery while preserving room chat and capture
ownership. Its Chromium phone profile records account readiness under throttled
network/CPU conditions without requesting the call-engine chunk.

`presentation.cjs` sends a controlled 1920×1080 canvas through native WebRTC and
reads its text from decoded remote video. It checks Details and Motion profiles,
data saver, simultaneous camera/voice progress, audio-only reception and camera
restoration without automatic capture. The CI media group applies an 800-kbit/s,
30-ms Linux downlink profile, then requires sustained 1080p recovery within
45 seconds. Compatibility runs exercise the same baseline without network shaping.
Neither run proves a native screen picker, physical display audio or speaker audibility.

`presentation-results.json` retains bounded frame, encoding, bitrate, loss and
probation observations, plus fixed-name negotiation summaries without raw SDP.
`impairment-state.json` records verified shaping installation and removal; a
successful cleanup command alone cannot establish a restored network. Presentation
server logs include passive native bandwidth/probing counters under a fixed test-only
debug profile. Keep failed phase observations and cleanup evidence together when
diagnosing recovery.

## Homepage layout without a backend

After building `web/dist` and installing the browser tooling above:

```sh
npm --prefix web/e2e run test:layout
```

This check renders production assets with intercepted room/account fixtures;
Chromium is the default, with `E2E_BROWSER=firefox` or `E2E_BROWSER=webkit` selecting
the other installed engines. It contacts no application server, grants no capture
permissions, and fails if the homepage requests media. Populated, empty, unavailable and filtered
directories are checked at 320, 375, 768 and 1440px, plus short landscape.
Long names, thumbnails, counts and badges must fit the card without overlaps or
horizontal scrolling; the last room and direct-join controls must remain reachable.
This is layout coverage, not backend integration or native mobile-browser proof.

The printed private artifact directory retains asset hashes, rendered geometry,
screenshots and browser cleanup results. `E2E_ARTIFACTS` may select a new directory;
an existing directory is rejected. CI retains the separate `homepage-layout` report.

## Silent UI review

After building `web/dist`, use a new private artifact directory:

```sh
E2E_BROWSER=firefox E2E_ARTIFACTS="$PWD/results/silent-ui-firefox" \
  node web/e2e/silent-ui.cjs
```

Chromium and Firefox run the real production UI at desktop, 320px and short
landscape sizes with explicit in-process HTTP/WS fixtures. No backend is started.
Guards installed before application code block capture, device enumeration,
peer creation, media playback, Web Audio and speech; a blocked call fails the run.
The homepage layout suite uses these same guards.

The review checks keyboard submission and cancellation, pending-auth ownership,
visible validation errors without moving keyboard focus, viewport-contained
dialogs, settings navigation and modal focus return. Screenshots, asset hashes,
guard counts and owned-browser cleanup are retained. It does not establish
physical-device or screen-reader behavior; native desktop keyboard policy still
applies, and button activation begins from an explicitly focused control.

## Firefox and WebKit

Chromium is the default. Install the other pinned engines and run each with a
fresh server:

```sh
npm --prefix web/e2e run install:browsers
test_media_ip="$(cargo run -q -p xtask -- media-ip)"
TEST_ANNOUNCE_IP="$test_media_ip" E2E_BROWSER=firefox cargo run -q -p xtask -- test-server npm --prefix web/e2e test
TEST_ANNOUNCE_IP="$test_media_ip" E2E_BROWSER=webkit cargo run -q -p xtask -- test-server npm --prefix web/e2e test
```

These engines may need LAN rather than loopback media candidates. The helper
validates address ownership; HTTP and database access remain loopback-only.
Media UDP already binds all IPv4 interfaces. WebKit fake capture is supported by
this runner on macOS only. Unknown engine names fail rather than fall back.
Tests use isolated profiles and fake capture without disabling autoplay policy.

## CI

[Browser compatibility](../../.github/workflows/browser-compatibility.yml) runs
Firefox on Linux and WebKit on macOS every Tuesday at 07:23 UTC. To run it on
demand, select **Actions → Browser compatibility → Run workflow**. Chromium
remains in the push/pull-request checks.

Each job creates and stops its own loopback PostgreSQL cluster and server.
`TEST_BROWSER_HTTPS=1` places an owned HTTPS/WebSocket proxy in front of that
server so WebKit can retain the production `Secure` refresh cookie. The proxy
uses a private one-day certificate; only opted-in test browser contexts ignore
its certificate error. `TEST_HTTPS_PORT` defaults to `TEST_SERVER_PORT + 1`.
Use the same opt-in when running the WebKit community suite locally.
Reports, screenshots and logs are retained for seven days; database files are
not uploaded. Firefox's unsupported capture-termination check remains an explicit
skip in the report.

## Coverage and diagnostics

`community.cjs` covers accounts/owned rooms, private-message
isolation and preferences, mentions, profiles/images, moderation, recovery,
preview, decoded video/audio, viewer controls, capture restart and mobile layout.
Participant hovercards open from roster and chat names; pointer movement into
the card, keyboard navigation, Escape, and Message/More actions use real room data.
Profile saves verify separate nickname/account-name labels and hovercard styling
without changing chat or roster colors. Room owners save independent name and
header-description appearances, which update other participants live and persist
when the Name & topic screen is reopened from Manage room.
The room-administration helper creates one uniquely named saved room, changes its
settings from the owner's unjoined home page, and reopens them to verify persistence.
It then admits receive-only participants to that room and manages it while the
owner stays in a different call: chat changes reach only the selected room and a
waiting participant is admitted from home. Instrumented administrative pages must
send zero joins and preserve capture counts; the test participants also capture
nothing. The helper removes only its generated room. This runs inside the owned
hosted community fixture, never against a deployed service.
Audio must be unmuted at positive volume with advancing playback. A separately
simulated autoplay rejection checks the visible retry button.

Signaling recovery closes only the owned browser WebSocket while fake audio/video
is active, separately for publisher and receiver. The check requires successful
session recovery without a fresh join, new media peers or recapture, plus decoded
video and audible audio progress during the interruption and after recovery.
Audio evidence includes decoded sample duration and energy from the playing track,
plus its linked native playout duration when supported. Other engines must advance
the element's playback clock. Chromium can freeze that clock after capture
replacement while native audio continues; packet arrival alone cannot pass.
A separate check pauses both server consumers, restores the broadcast through
the UI while signaling is offline, then requires server resume acknowledgements
and decoded audio/video progress after recovery with the original peers/tracks.
This does not simulate UDP failure, a network outage or expired reconnect grace.

The interrupted-setup check uses a separate routed signaling connection to the
real server. After the server creates both transports, it closes the two owned
socket ends before delivering the receive-transport reply. Recovery must reclaim
and rejoin the room, create fresh transports without capture, and deliver decoded
audio/video after the user explicitly enables the camera and microphone. No
protocol success, native peer connection or RTP statistics are synthesized.
The same recovered client then loses a microphone pause command before it reaches
the server; socket closure is delayed beyond the acknowledgement timeout to
exercise delayed failure detection. After signaling recovery, the test requires a
correlated server acknowledgement, removal of the remote audio element, unchanged native peers and
no replacement transports or producers. Explicit unmute must restore decoded
audio/video progress.

The ICE restart check signals a connection failure on each owned peer. It observes
each restart the browser sends and its matching server acknowledgement. Both native peer connections must
install different remote ICE credentials, keep their identities and tracks,
and resume decoded audio/video progress. Credentials stay inside the browser
and are not written to reports. The default run uses direct media paths.

To run the same suite through an owned local TURN relay, install coturn **4.18.0**
(for example, `brew install coturn`) and run:

```sh
TEST_ANNOUNCE_IP="$(cargo run -q -p xtask -- media-ip)" TURN_E2E=1 E2E_BROWSER=chromium \
  cargo run -q -p xtask -- test-env npm --prefix web/e2e test
```

Repeat with `E2E_BROWSER=firefox` and, on macOS, `webkit`. The helper generates its
own shared secret and 60-second credentials, binds the relay's client listener
only to loopback, and restricts relay peers to the selected local media address.
`TEST_TURN_PORT` defaults to 34790. Existing deployment TURN configuration is
ignored. The generated secret file is deleted after owned-process cleanup;
`turn-shutdown.json` records coturn's exit and whether cleanup needed escalation.

The browser sets native `iceTransportPolicy: 'relay'`; it still uses real server
credentials, native RTC, and decoded fake-device media. The ICE test publishes
in both directions, waits for the original TURN credentials to expire in real
time, and requires selected relay candidates with actual traffic. Chromium and
WebKit must rotate credentials and select fresh allocations without replacing
peers or tracks. Firefox must close old transports, rejoin with capture off,
and publish successfully through the relay after explicit camera/microphone
activation. WebKit uses a second owned browser process for the other publisher:
[its capture policy](https://webkit.org/blog/7763/a-closer-look-into-webrtc/)
silences capture in earlier tabs when another tab acquires the devices, including
the mock devices. Both browsers are closed during cleanup.
The test allows ICE nomination to finish before checking new paths;
applying an SDP alone does not prove that traffic has switched allocations.
This adds about one minute and does not exercise external NAT, TLS relays, or
physical network loss. It is an optional local check, not part of default CI.

Capture termination is simulated on owned fake tracks. The check verifies remote
removal, controls, restart guidance, preservation of the other capture kind and
no automatic recapture. Firefox suppresses the synthetic track event; the runner
probes support and reports this scenario as **skipped**, not passed. Native Firefox
device termination still needs manual testing.

The helper prints the artifact directory; set `E2E_ARTIFACTS` to choose one per
run. It contains `server.log`, screenshots and `community-results.json` with
engine details, completed/skipped checks and failures. Failure diagnostics may
include local network addresses; keep artifacts private. Discard the test database
afterward, including any remaining accounts.

Connection failures also record transceiver state, sanitized SDP summaries and
the latest 128 ICE events per peer, including candidate address classifications.
These snapshots exclude raw SDP, candidate addresses, ICE credentials,
fingerprints and track identifiers.

To isolate native ICE gathering without the app or database:

```sh
ICE_ISOLATION_E2E=1 E2E_BROWSER=webkit node web/e2e/ice-isolation.cjs
```

The check uses fresh browsers for receive-only offerer and answerer roles, with
no capture or ICE servers. Each must publish a candidate and finish gathering
within 15 seconds. `ice-isolation-results.json` contains sanitized snapshots;
this does not test connectivity or media. CI runs it after the community check,
including when that check fails.

For a same-host comparison, run **Actions → ICE isolation → Run workflow**.
It runs WebKit and Chromium on one hosted Mac without building the app, retaining
both reports even when a probe fails. Each engine keeps its existing launch options.
The manual workflow also reads the mDNSResponder service state, tests WebKit's
native macOS mDNS registration API with an owned random `.local` name and a
five-second deadline, and summarizes narrowly scoped WebKit/mDNS sandbox logs.
The registration is removed when its service connection closes. Only fixed
stages, numeric error counts and interface counts are retained; raw logs,
addresses and host names are discarded. These mDNS diagnostics change no OS or
browser settings.

The two mDNS workflow steps now use `cargo run --locked -q -p simplestchat-ci -- mdns
preflight|snapshot --artifact-only`. Both modes are one owned Rust transaction;
the original `build/test-mdns.mjs` and native C probe remain byte-retained
references. Existing opt-in, assigned-address, private artifact names, ordering
and one-minute steps are preserved. Remaining-time admission can refuse with
124; no cold compiler/runtime timing is asserted. Local callers can omit
`--artifact-only` for bounded JSON stdout under a 90-second entry policy. See
`docs/testing.md` for cleanup, privacy, parser and scheduling boundaries.

A separate WebKit comparison explicitly disables `ICECandidateFilteringEnabled`
for each fresh owned test page using the pinned browser's Inspector protocol.
Its requested and applied setting is recorded separately from the unchanged
baseline report. This comparison opens no capture device and retains the same
native candidate-publication and gathering-completion assertions. It does not
change the application, installed browser profiles, or OS privacy settings.

Hosted WebKit compatibility uses `WEBKIT_TEST_NETWORK=1` for its disposable
community and native ICE pages. A same-host comparison established that the
default WebKit filtering path stalls while its page-only
`ICECandidateFilteringEnabled=false` setting publishes native host candidates
and completes; native mDNS registration succeeds on that host. The maintained
helper is tied to the audited Playwright 1.64.0 implementation, applies the
setting before navigation and before a replacement WebProcess resumes, and
fails the run if configuration fails. Reports record the setting and number of
native applications for each page. Offer/answer negotiation, candidate gathering,
media capture, decoded receive, continuity and real ICE restart checks remain
native and retain their assertions. This controlled network does not test the
default WebKit host-address privacy policy; the manual baseline remains available.

## Accessibility

With the same pinned browser tooling, built UI and disposable-service setup:

```sh
ACCESSIBILITY_E2E=1 cargo run -q -p xtask -- test-env \
  node web/e2e/accessibility.cjs
```

The separate `accessibility.cjs` runner uses axe-core WCAG 2 A/AA, 2.1 A/AA and
2.2 AA tags without disabling rules or excluding elements. It scans public join,
sign-in/register, room creation, joined chat, account and all personal/room
settings tabs on desktop and 320px layouts, plus light/dark Help. Keyboard checks
exercise actual chat overflow and the newest-message button, native dialog
Escape/focus restoration, and Help opening in a separate tab while the room stays
connected. It does not turn on capture.

`accessibility-results.json` records rule IDs, impacts, bounded selectors and
computed contrast styles for violations **and incomplete findings**, not DOM HTML.
Text-fragment rectangles and center hit tests aid review; they do not prove full
visibility. Evidence is limited to 50 targets, 32 text nodes/fragments per target
and six ancestors, with no text, form values or image URLs retained. A separate
rendered-avatar check enforces opaque initial/background contrast of at least
[4.5:1](https://www.w3.org/WAI/WCAG22/Understanding/contrast-minimum.html).
Violations or functional failures exit nonzero. `incomplete`
findings remain in the report for manual review; a passing run is not full WCAG
conformance or screen-reader/mobile-browser coverage. CI preserves its separate
`accessibility-e2e` artifact for seven days. Use a unique `E2E_ARTIFACTS` directory
to keep local runs separate.

## Repeated-session lifecycle check

After building the server/UI and installing Chromium, run the optional gate with
fresh owned services:

```sh
LIFECYCLE_E2E=1 cargo run -q -p xtask -- test-env \
  node web/e2e/lifecycle.cjs
```

Two synthetic-media clients reuse the same pages across join, publish, stop and
leave cycles. Defaults are six cycles with 30 seconds of measured media per
cycle. `LIFECYCLE_CYCLES` accepts 3–10; `LIFECYCLE_MEDIA_SECONDS` accepts 30–120.
This takes several minutes and is not part of `npm test` or default CI.

The check covers signaling resume and actual expiry of the server's unchanged
30-second grace period. It holds one replacement WebSocket handshake, observes
membership expiry, then permits the real server response and fresh rejoin.
It does not simulate a UDP outage, change OS networking or forge protocol replies.
Rejoining must release old media without automatically recapturing devices.

`lifecycle-results.json` retains bounded native media counters, resource snapshots,
recovery evidence and server counts. After each leave, media resources and room
memberships must be released; the join screen intentionally retains one signaling
socket per page. Server connections must reach zero after browser closure.
Browser cleanup must observe an unforced, zero-status process exit. Graceful
closure has a 10-second limit, forced cleanup a further 5 seconds, and finalization
a 25-second watchdog; any escalation fails the run.
The helper supplies its own temporary metrics credential; reports do not retain it.
Use a fresh `E2E_ARTIFACTS` directory and keep reports private.

JS heap, DOM counters and server RSS are informational trends, not hard leak or
capacity budgets. Sampled decode/playback progress does not prove uninterrupted
media, and zero membership gauges do not audit every native allocation. Real
browser/device checks in the [manual checklist](../../docs/testing.md#manual-release-checklist)
remain necessary.

## Populated-room UI stress

Build the release server/UI and install Chromium, then run with fresh services:

```sh
UI_STRESS_E2E=1 TEST_SERVER_BINARY="$PWD/target/release/simplestChat" \
  cargo run -q -p xtask -- test-env \
  npm --prefix web/e2e run test:stress
```

The default full profile joins two authenticated browser users and 38 protocol
guests to one stored room. It sends 960 messages at up to eight per second,
exercises the 300-message history bound, and holds one owned replacement signaling
handshake while chat continues. Every participant must receive the expected
messages; the reconnecting browser must recover unseen text without a full rejoin.
Both desktop and 375px Chromium views exercise typing, preserved drafts,
scrollback and keyboard-operated settings. Capture is blocked and any request
for it fails the test. This is not 40 full browsers or physical-mobile coverage.

Joins are spaced 6.3 seconds apart without changing production admission or chat
limits. Allow about seven minutes. `UI_STRESS_PROFILE=smoke` instead uses two
browser users, four guests and 48 messages; it checks the harness, not history
rollover or long-session reliability. CI runs smoke and retains its diagnostics;
the full profile is manual. Neither profile runs under `npm test`.

`ui-stress-results.json` records delivery/replay correctness, browser errors,
main-thread timings, JS heap/DOM counters and server RSS/counts. Unexpected
signaling disconnects fail even if automatic recovery succeeds. Explicit leaves,
owned-room deletion, zero remaining server memberships/connections and clean
browser/server exits are required. The helper supplies a private, temporary
metrics credential; reports exclude passwords, tokens and message contents.

Concurrent traffic failures identify the first failing task: `sender`,
`interactions` or `reconnect`. Sampling failures use fixed operation codes for
RSS, page observation, CDP, timing summaries and metrics reads/decoding; existing
gate codes are preserved. Native exception messages and stacks are excluded.
The workload step includes the final report assertion, so a completed negative
report fails that step. Workload schedules, deadlines, queue gates and cleanup
requirements are unchanged.

Timings are informational, not INP, capacity or memory-leak guarantees. Animation
frame callbacks do not prove paint. Compare identical harnesses and workloads
with frozen assets, fresh databases and no competing builds; use multiple
alternating pairs before setting regression thresholds. Use a fresh
`E2E_ARTIFACTS` directory for each run and retain failed reports separately.

## Informational browser/API performance

With the disposable database still running and the UI already built:

```sh
cargo build --locked --release --bin simplestChat
PERFORMANCE_E2E=1 RUN_LABEL=local-sample \
  TEST_SERVER_BINARY="$PWD/target/release/simplestChat" \
  cargo run -q -p xtask -- test-server node web/e2e/performance.cjs
```

`browser-performance.json` records navigation/paint, Chromium task/heap samples,
bundle identity/transfers, two-user registration and room creation, ten paced
chat deliveries and five seconds of fake-camera decoding. The script checks
frame progress, page errors and cleanup; failures exit nonzero.

First-frame timing requires positive native decoded-frame counters and remote
video dimensions; it includes automation/polling delay. The five-second counter
delta confirms decode progress, not uninterrupted playback. Use fresh artifacts:
existing reports or pending writes are rejected. A nonpassing report is retained
before browser cleanup; only completed cleanup and report writes permit success.

For comparisons, follow [performance](../../docs/performance.md): use release
builds, the same pinned browser, fresh databases and alternating revision order.
`TEST_SERVER_WORKDIR` selects the checkout/assets served by `TEST_SERVER_BINARY`;
the test command still runs from the current repository. Label reports with
`SERVER_REVISION`, `FRONTEND_REVISION`, `BUILD_TOOLCHAIN` and `RUN_LABEL`.

Limits: patched headless engines, fake capture and resized desktop viewports do
not establish branded-browser, physical-device or mobile behavior. Performance
samples include automation overhead and unflushed OS caches; they are not
whole-browser resource measurements or production-capacity budgets.

## Other checks

`npm --prefix web/e2e run test:resilience` loads the current production assets
with isolated HTTP and WebSocket fixtures; build `web/dist` first and do not
rebuild it during the run. No server, database or capture device is used. The
suite checks native dialog keyboard ownership, blocked/quota-exhausted storage,
late room creation, capability-specific onboarding, stable roster focus and
hidden roster removal. Joined-room checks cover the compact header, video-column
call controls, full-height side panels, conversation pills and private drafts,
focus restoration, and long chat drafts at 320×568, 390×844 and 844×390 with the emoji
picker open. Desktop keyboard and emulated touch contexts check multiline
composition and sending. Participant hovercards share those interaction checks,
stay within the viewport on touch, and keep the local nickname visible. Delayed
profile responses cannot overwrite another card or reopen one after leaving;
departed chat senders show their offline identity without live actions. The full
profile action refreshes the selected account, and detaching a chat name closes
its open card. Tab and Shift+Tab preserve the surrounding keyboard order.
Unexpected page errors or any capture request fail.

Set `E2E_ARTIFACTS` to an output directory, or allow a fresh temporary directory.
The runner saves a JSON result, small-screen screenshots and owned browser
cleanup evidence. Its 60-second work deadline and existing browser cleanup
deadlines bound failures. These mocked backend and resized desktop browser
checks complement the real community suite; they do not prove native mobile,
screen-reader, backend or media behavior.

See [testing](../../docs/testing.md) for unit, database and container checks.
`community.cjs` is the maintained browser gate. The older non-CI `checklist.cjs` was
removed in September 2026: it drove a deployed server through a tunnel and expected the
native alerts and prompts the client no longer uses.
