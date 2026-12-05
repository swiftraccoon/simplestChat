# Deployment and security

Deploy one application replica behind an HTTPS reverse proxy, with PostgreSQL
and optional TURN. WebAuthn challenges, rate limits and room/media state are
process-local; multiple replicas require a shared-state and routing design.

## Capacity planning and scaling

### Supported operating model

The supported topology is one application process with several native media
workers, PostgreSQL, an HTTPS reverse proxy and optional TURN. The reverse proxy
handles HTTPS and WebSocket upgrades. Media reaches the worker's announced UDP
address directly or through TURN; an HTTP load balancer does not distribute that
media. Adding workers distributes rooms and a large room's receive-side work
inside the process. Publishers in a room still share its primary worker, so
additional CPUs do not multiply every workload's capacity equally.

Scale this topology vertically first. Set the actual application CPU and memory
budgets, worker count, sold network-port speed and monthly transfer allowance.
The reference estimates come from a particular measured CPU and media policy;
use the capacity runner on a disposable host to validate the intended workload
before admitting that many users. The runner generates load and is a separate,
explicitly operated measurement step, not part of ordinary setup.

The `load_test capacity suggest` adviser and the managed Ansible deployment's
group variables carry the same calculation; tests compare both with the answers
recorded from the Python model they replaced. The model bounds meeting and webinar
estimates by CPU, measured per-participant memory with a twofold allowance, and
80% of the sold network port. Default workers are bounded at 64 and generated
room ceilings at 10,000, matching runtime constraints. A calibrated
`scpub_webinar_viewers_per_worker` override changes the CPU projection while
retaining reference per-viewer memory and egress costs. Explicit connection or
room overrides are operator policy and can exceed the estimate; they require
their own justification and measurement.

| Example host | Application workers | Proposed connections | Main limiting resource |
|---|---:|---:|---|
| 4 vCPU, 12 GiB, 1 Gbit/s | 3 | 525 | Reference webinar CPU estimate |
| 8 vCPU, 16 GiB, 1 Gbit/s | 7 | 800 | Network port |
| 8 vCPU, 2 GiB, 1 Gbit/s | 7 | 400 | Application memory estimate |
| 128 vCPU, 256 GiB, 40 Gbit/s | 64 | 11,200 | Worker bound; each room remains capped at 10,000 |

These examples compare the same reference workload; they are not throughput
guarantees or recommended production service levels. Particularly small hosts
can have service memory ceilings whose sum exceeds physical RAM: Docker ceilings
are not reservations. Leave measured headroom for PostgreSQL, TURN, proxy,
kernel buffers and maintenance. Track resident memory, cgroup pressure and
transfer consumption alongside CPU. Fast overload can outrun a sampling guard.

### A practical expansion sequence

1. Establish a baseline using real-browser first-frame latency, media quality,
   join refusals, per-worker CPU, pool acquisition time and sustained egress.
   Distinguish many small meetings from one publishing grid or one presenter
   with viewers. Each puts pressure on a different resource.
2. Produce candidate settings with `load_test capacity suggest`, then run the
   binary's offline `--check-config` with the intended environment. Validate the
   host's CPU quota, memory ceiling, worker UDP range, announced addresses,
   firewall, TURN limits and transfer budget together.
3. Increase one constrained resource or policy at a time. Raising connection
   limits alone does not provide CPU, memory or network capacity. Raising the
   viewer bitrate cap changes both feasible grid size and egress. A shared-NAT
   venue may need higher per-address admission limits even at modest total load.
4. Apply through the maintenance workflow, with a backup and reviewed recovery
   path. Process-local calls are interrupted by replacement. A quiet-window
   observation cannot guarantee an empty server when admission remains open.
5. Repeat the browser and media checks, compare to the baseline, and inspect
   refused admissions and database queueing during the target load. Keep the
   previous artifact, configuration and backup evidence until the new operating
   point has been assessed.

The PostgreSQL application pool is configurable, but additional connections can
increase contention rather than reduce latency. Budget the sum of all pools
plus maintenance and monitoring below PostgreSQL's available slots. Signed-in
sockets still periodically validate sessions; at large authenticated populations
this workload needs direct measurement. Neither a larger pool nor readiness
success establishes an authenticated-user capacity guarantee.

TURN's `max-bps` and `bps-capacity` use **bytes per second**. The managed defaults
are 500,000 bytes/s per allocation (4 Mbit/s) and half the sold port in aggregate:
62,500,000 bytes/s on a 1-Gbit/s port. `total-quota` counts allocations, not people;
one browser can need more than one allocation. Measure allocation count and
bidirectional relay traffic before treating a connection estimate as a relayed
user estimate.

### Multiple application nodes: required design work

Running additional replicas behind round-robin HTTP routing is not supported.
Sharing PostgreSQL does not share active rooms, native routers, reconnect grace,
passkey challenges, rate-limit windows or revocation notifications. Ordinary
browser affinity also cannot ensure that different participants in one room
reach the same room owner. Readiness routing and affinity alone do not resolve
these ownership requirements.

A future multi-node implementation needs an explicit room directory and a
single live owner for each room generation, with leases and fencing so an old
owner cannot publish after replacement. Admission must route both a room's
initial join and every reconnect to that owner, or return a deliberate
relocation response the client understands. Node identity, public media
addresses and TURN reachability must travel with the selected owner.

Account ceremonies and session revocation need shared or correctly routed
state, and admission limits need an explicit cluster-wide or per-node policy.
Control notifications require ordered delivery and a replay/snapshot recovery
contract. Capacity placement should account for primary-worker load, receive
load, memory and egress rather than socket count alone. A shared database pool
budget and migration ownership are also necessary as processes multiply.

Finally, define failure behavior before claiming availability: a failed SFU
cannot transparently transfer its live native transports to another process.
Clients need a bounded reconnect/renegotiation path with observable interruption.
Exercise stale ownership, node loss, rolling drain, expired leases, duplicate
notifications and database outages in integration tests before enabling multiple
nodes. The present worker-recovery reservation and overflow reconciliation
improve one process; they do not implement this distributed protocol.

## Production setup

Run the host-side setup and Compose commands in this section from a root shell
(`sudo -i`), with the checkout as the working directory. The files beneath
`/etc/simplestchat` belong to root and stay readable only by their owner. Run Caddy
through its system service with the separate private environment file described
below; the interactive shell is for setup, not the long-running proxy.

For repeatable VPS preparation and private container benchmarks, see the
[operations automation](../ops/ansible/README.md). It prepares the host without
starting a public chat service. The application remains packaged by Docker;
Ansible does not install a second native Rust/Node build on the host.
The separate [public VPS playbook](../ops/ansible/PUBLIC.md) adds pinned Caddy,
socket-only PostgreSQL, protected credentials and an initial guest lobby.
For routine updates to that prepared host, use the
[single-command release](../ops/ansible/RELEASES.md#routine-update-use-the-image-ci-tested).
It deploys the exact image retained by successful CI without rebuilding, replacing
only the application while keeping the database and proxy running. Schema or
supported settings changes use the separate
[direct maintenance workflow](../ops/ansible/RELEASES.md#stage-then-run-native-maintenance):
stage the signed application, then authenticate and install/upgrade the separate
native Ops helper before canonical maintenance. The caller joins the retained
original signed application predicate and staged manifest hash to the same Ops
repository, revision, run and attempt; retained JSON alone is not authentication.
The frozen deployment wrapper does not supply that workflow's new typed Ops
inputs. The application remains containerized, and Ansible keeps its documented
role.

1. Point your domain at the host and set Caddy's `CADDY_DOMAIN` environment
   variable (or edit its example hostname). Set `ALLOWED_ORIGINS` to the exact
   external HTTPS origin. `CADDY_UPSTREAM` defaults to `127.0.0.1:3000`; use
   `simplestchat:3000` for a proxy on the application's Compose network.
2. Expose TCP 80/443 and the media worker's UDP ports starting at 40000. Keep
   TCP 3000 private. Set `ANNOUNCE_IP` to the address clients can reach, and
   `ANNOUNCE_IPV6` beside it on a dual-stack host: Compose publishes the media
   ports on both families, and each family gets its own listener.
3. Keep runtime secrets outside the repository in an owner-readable file
   (mode `0600`). Generate each with `openssl rand -base64 48`; use independent
   metrics, proxy and TURN secrets. Access tokens need no secret: they are opaque
   handles the database holds as digests.

Example `/etc/simplestchat/runtime.env`:

```dotenv
ANNOUNCE_IP=203.0.113.10
ALLOWED_ORIGINS=https://chat.example.com
REGISTRATION_ENABLED=false
ALLOW_AD_HOC_ROOMS=false
METRICS_TOKEN=<independent-random-value-at-least-32-bytes>
TRUSTED_PROXY_SECRET=<independent-random-value-at-least-32-bytes>
DATABASE_URL=postgres://app_user:password@db.example.com/chat?sslmode=verify-full
```

Registration and ad-hoc rooms default off. While registration is closed, an
existing account can still let one person in with a registration invite code
(five unused per account, a week each; see [the protocol](protocol.md)). Open
registration only for controlled enrollment or after adding verification and
abuse controls; email ownership is not verified. Authenticated users can create persisted rooms without enabling
ad-hoc room creation. Add passkey and TURN settings from
[configuration](configuration.md) if needed.

For a guest-only installation, omit `DATABASE_URL` and deliberately set
`ALLOW_AD_HOC_ROOMS=true` so the first guest can create a room. Database-backed
installations may keep ad-hoc creation closed and create a persisted room through
an account. The managed deployment instead seeds its owner and lobby explicitly.

Keep an overlay such as `/etc/simplestchat/compose.runtime.yml` outside the checkout:

```yaml
services:
  simplestchat:
    env_file:
      - /etc/simplestchat/runtime.env
```

Complete [database migrations](#database-migrations-and-tls), then start the
service. Both `--env-file` interpolation and the service's `env_file` injection
are needed: the base file's `environment` entries outrank `env_file`, so each
variable it lists takes its value from the `--env-file` file, or the base
file's default when that file does not set it:

```sh
docker compose \
  --env-file /etc/simplestchat/runtime.env \
  -f docker-compose.yml \
  -f /etc/simplestchat/compose.runtime.yml \
  up --build -d
```

For deployment of an already-tested image, set `SIMPLESTCHAT_IMAGE` in the private
runtime environment to its registry digest (`repository@sha256:...`) or an exact
local image ID (`sha256:...`). Use the same Compose files with
`up --detach --no-build --pull never`. The image must already exist on that host;
pull or load the chosen immutable artifact explicitly beforehand. This preserves
the tested artifact instead of rebuilding it during deployment. Registry tags
alone, including commit-named tags, are not immutable identities.

The supplied Compose service runs unprivileged with a read-only filesystem.
HTTP/WebSocket is published only on host loopback; media UDP is public.
Compose requires `ALLOWED_ORIGINS` and `TRUSTED_PROXY_SECRET` because the backend
sees the proxy through a Docker bridge.

Size the app from the host, not from any particular VPS: one media worker per
CPU given to the app, all but one CPU of a dedicated host, and the memory beyond
a quarter (at least 1 GiB) kept for the database, the proxy and the system.
The [built load-test binary](../load_tests/README.md#build-and-run), invoked as
`load_test capacity suggest --vcpus N --memory-gib M [--port-mbps 1000]`, prints
`MEDIA_WORKERS`, `SIMPLESTCHAT_CPUS`, `SIMPLESTCHAT_MEMORY_LIMIT`,
`MAX_CONNECTIONS`, `MAX_ROOMS` and `RTC_PORT_END` for that host with what they
carry per room shape, from ceilings measured on a 4-vCPU reference VPS or from a
`load_test capacity run` report of your own host, which also gives
`MAX_PARTICIPANTS_PER_ROOM` and the socket-buffer sysctls
([sizing a host](performance.md#sizing-a-host)). The managed deployment derives
the same numbers from the host's facts and the inventory overrides any of them
([ops/ansible/PUBLIC.md](../ops/ansible/PUBLIC.md)). At startup the server logs
its sizing (workers, CPU quota, memory limit, the participants those project to)
and warns when workers outnumber the quota, CPUs sit idle or `MAX_CONNECTIONS`
is out of proportion. Keep `RTC_PORT_END`, the published UDP range and firewall
rules aligned: each worker needs one port starting at 40000. Resource limits
are not capacity guarantees. Compose sets the file-descriptor limit to 65536; configure an
appropriate limit separately for native deployments.

Raise the kernel's socket buffer ceilings on the host: each media worker asks
for 1 MiB receive and send buffers on its listener (`WEBRTC_RECV_BUFFER_BYTES`,
`WEBRTC_SEND_BUFFER_BYTES`), and the kernel silently clamps the request to
`net.core.rmem_max` and `net.core.wmem_max`, which default to 208 KiB. At that
default the kernel sheds millisecond bursts of the primary worker's inbound
media throughout a loaded room (1–4 % of its datagrams on the two-worker
production shape at 200 publishers), and a handshake whose final flight was
among them cost the client its call; 1 MiB absorbs those bursts. It does not
rescue a worker that falls behind for seconds, so size rooms with
`MAX_PARTICIPANTS_PER_ROOM` (see [performance results](performance-results.md),
which also show why a much deeper buffer only adds delay). These sysctls are
not namespaced, so a container
cannot set them; the server logs a warning at startup while a ceiling is below
its request. The managed host applies them through `ops/ansible/tasks/host.yml`;
elsewhere, set the ceilings to at least the configured sizes:

```sh
printf 'net.core.rmem_max = 2097152\nnet.core.wmem_max = 2097152\n' \
  | sudo tee /etc/sysctl.d/90-simplestchat-media.conf
sudo sysctl -p /etc/sysctl.d/90-simplestchat-media.conf
```

Media is reachable over UDP only by default, and a deployment without TURN
turns away every client whose network blocks outbound UDP. To offer ICE-TCP as
well, publish the same port range over TCP in Compose (a second `ports` entry
ending in `/tcp`), open it at the provider firewall, and set
`WEBRTC_SERVER_TCP=true`; the weekly performance workflow proves the TCP path
with UDP blocked. TURN over TCP or TLS (coturn, `TURN_URLS`/`TURN_SECRET`) provides
another path when clients cannot reach the media ports. A symmetric NAT alone
does not require TURN when the browser can reach this public ICE-Lite server;
the browser initiates the connection, as described in the
[mediasoup deployment guidance](https://mediasoup.org/faq/#running-mediasoup-in-hosts-with-private-ip-aws-google-cloud-azure).
Networks allowing only outbound TCP 443 need a relay listening on that port on
a separate address from the HTTPS proxy. See the relay controls below.

## Database migrations and TLS

Run migrations from the repository root using a DDL-capable role. Use a separate
runtime role with only the required table permissions:

```sh
# Owner-readable /etc/simplestchat/migration.env contains only:
# DATABASE_URL=postgres://migration_user:<password>@db.example.com/chat?sslmode=verify-full
cargo install sqlx-cli --version 0.9.0 --no-default-features --features postgres,rustls
set -a
. /etc/simplestchat/migration.env
set +a
sqlx migrate run
unset DATABASE_URL
```

SQLx 0.9 does not publish a CLI lockfile. If deployment-tool reproducibility is
required, package this pinned CLI with a reviewed lockfile; application builds
still use their checked-in `Cargo.lock`.

Migration 011 enables `pg_trgm`. Grant the migration role permission to create
that trusted extension, or have a database administrator install it first.

Non-loopback database connections require `sslmode=verify-full`. For a private
CA, append `sslrootcert=/path/to/ca.pem` to the URL and mount the certificate
read-only at that path. Loopback and Unix sockets are available for development.
Leave `RUN_MIGRATIONS=false` in production; startup migration is a local convenience.

Runtime connections use statement, lock and idle-transaction timeouts of 10, 5
and 15 seconds. The separate SQLx migration command does not inherit them.

## Reverse proxy and metrics

Set the same `TRUSTED_PROXY_SECRET` in the application and Caddy service
environments. Use a root-readable `EnvironmentFile` for Caddy containing only
this secret; keep it out of the Caddyfile, command arguments and logs.

Caddy overwrites `X-SimplestChat-Proxy` with that secret. The backend then trusts
the proxy's appended client address instead of arbitrary client-supplied
`X-Forwarded-For` values. Validate the edited configuration before starting or
reloading Caddy:

```sh
caddy validate --config Caddyfile
```

Caddy terminates TLS, sets the transport and isolation headers and blocks public
`/metrics` access. The content security policy is the application's: Caddy carries
the same text only as a default (`?Content-Security-Policy`) for responses it
answers itself, because a header block that deletes `Server` is deferred and a
plain `Set` would replace the tighter sandbox policy that attachment downloads,
room images and avatars send. Keep the two texts identical; a Rust test compares
them.
Configure Prometheus to scrape the loopback backend with bearer authentication:

```sh
curl --fail \
  -H "Authorization: Bearer ${METRICS_TOKEN}" \
  http://127.0.0.1:3000/metrics
```

`METRICS_TOKEN` must be at least 32 bytes; without it the endpoint returns 404.
Keep tokens out of command history and monitoring logs. Monitor active
connections, rooms, participants, errors and message latency. The
`simplestchat_media_workers_live` gauge counts open workers with open WebRTC
listeners. A timed-out snapshot omits that gauge and reports
`simplestchat_media_workers_snapshot_complete 0`; it is unknown capacity, not
zero live workers. A worker that dies is recreated and its rooms are told to
rejoin; `simplestchat_media_worker_deaths_total` counts those interruptions.
If recreation fails the gauge stays low until the server is restarted.

Alert on the rejection counters as well: `simplestchat_api_requests_rejected_total` (HTTP 429/503 from rate limits, concurrency caps, the password lane or a busy service) and `simplestchat_upgrades_rejected_total` (WebSocket upgrades refused by handshake, connection or per-IP limits), and on `simplestchat_media_worker_deaths_total`, because each death interrupts that worker's calls even though the worker is recreated. `simplestchat_connection_permits_in_use` is the quantity `MAX_CONNECTIONS` is enforced against, including handshake authentication work, and can exceed `simplestchat_connections_active`.

**Saturation.** `simplestchat_cpu_saturated` is 1 while the process's cgroup is throttled for more than half of its enforcement periods or its CPU pressure exceeds the configured level; `/ready` returns 503 and fresh joins are refused (counted by `simplestchat_joins_refused_saturated_total`) until the signals fall below half the thresholds. `simplestchat_cpu_throttled_fraction` and `simplestchat_cpu_pressure_some_avg10` are the raw readings, and the two `_available` gauges say whether the cgroup files were readable. `simplestchat_memory_saturated` is 1 while `simplestchat_memory_usage_fraction` (memory in use over the cgroup limit, readable when `simplestchat_memory_limit_available` is 1) has reached `MEMORY_SATURATION_FRACTION`; it refuses joins and fails readiness the same way and clears below 90 % of the threshold. `simplestchat_media_worker_cpu{worker="N"}` is each media worker thread's share of one core over the same window and `simplestchat_media_worker_saturated{worker="N"}` is 1 while it exceeds `CPU_SATURATION_WORKER_UTILIZATION`: a room's producers live on one worker and its viewers spread to other workers once that worker carries 64 consumers, so a room with many publishers can still pin its primary core while the quota shows headroom; rooms on that worker refuse fresh joins (same counter), new rooms and new viewers are placed on another worker, and `/ready` fails only when every worker is saturated. Alert on the saturated gauges and on the refusal counter: all mean users were turned away and the host, the quota, the worker count or the connection limit needs revisiting. `MAX_PARTICIPANTS_PER_ROOM` (derived from host capacity in the public template) bounds room membership, while `MAX_BROADCASTERS_PER_ROOM` (30 in the public template) separately bounds publishers, and `simplestchat_client_events_duration_seconds{name="media_first_video_frame",outcome="ok"}` records real browsers' time from attaching a remote track to its first frame (Firefox reports the first decoded frame), the latency figure to watch rather than the synthetic generator's connection setup time. See [capacity](performance-results.md) for how the limit was chosen.

**Media quality, server side.** The bounded sampler reports SFU transmission scores,
spatial layers, receive-transport loss and outgoing bitrate estimates. Current
score/loss/bitrate distributions are disjoint **gauges** labeled `upper_bound`,
with gauge `_count` and `_sum`; they are not cumulative histogram buckets. Score
boundaries are exact values 0–10; loss/bitrate boundaries describe nonoverlapping
intervals. Never apply `rate()` or `histogram_quantile()` to these snapshots.
Check `simplestchat_quality_sample_available`, sample age/duration/completeness and
participant/transport coverage before interpreting any distribution. Failed or
unrequested transports are unknown, not healthy samples. Partial samples are
expected when the configured budget cannot cover every participant; persistent
budget exhaustion needs investigation. The layer-change counter remains a
monotonic count of worker requests that actually change preferred layers.

**Canary.** The [Canary workflow](../.github/workflows/canary.yml) runs two owned
headless Chromium clients hourly, first on the normal path and then forced through
TURN. Both must decode video at least ten frames per second, receive audio packets and
keep video packet loss at or below two percent with no three-second decoded-frame
stall. The normal scenario verifies a direct current selected ICE pair; the relay
scenario verifies selected
local candidate types. Local impairment tests retain their stricter zero-loss baseline.
Canary clients explicitly leave before closing, preventing reconnect-grace overlap. Synthetic media uses a dedicated reserved room; configure
`CANARY_ORIGIN` and `CANARY_ROOM`. Missing configuration fails visibly. The separate
[availability workflow](../.github/workflows/availability.yml) checks public HTTPS
readiness every ten minutes. GitHub schedules may be delayed and are not a
sub-minute uptime guarantee. No workflow posts chat messages.

Use `GET /health` for process liveness and `GET /ready` for load-balancer
readiness. `/ready` returns 503 when no media capacity remains, a configured
database fails its one-second probe, or shutdown has begun. Probe concurrency
is capped at four (additional probes return 503).
Guest-only mode does not require a database. This does not verify client ICE or
TURN connectivity; see
[readiness details](configuration.md#health-and-readiness).

Stop the application with `SIGTERM` (as Compose does). It closes admission,
notifies existing sockets, cancels reconnect grace, and drains room/media/DB
resources. Cleanup stages have 16 seconds of total asynchronous budgets, up to
200 ms for an enabled diagnostic recorder to close, and one second for runtime
teardown; incomplete cleanup stages log errors and exit nonzero.
Keep Compose's 30-second hard-stop allowance for stalled native code. Existing
requests may finish during drain; shutdown is not a delivery or transaction
completion guarantee. See [shutdown behavior](configuration.md#shutdown).

## TURN relay controls

Joined clients receive TURN credentials reusable until expiry. The lifetime is
also the longest a relayed call can last, because coturn refuses allocation
refreshes with an expired credential and an undisturbed call never restarts
ICE; the default is one day. Bound abuse with coturn's per-user/total
allocation and bandwidth quotas rather than with a short lifetime.
Restrict relay destinations, especially loopback, private, link-local and
cloud-metadata networks unless explicitly required. Monitor allocations and
egress: the application issues credentials but cannot enforce coturn's relay
destinations.

## Updates and validation

Review Dockerfile image digests and the
[Python build-tool pins](../build/pip-constraints.txt) regularly and after security
advisories. Verify replacement multi-architecture digests with
`docker buildx imagetools inspect <image-tag>` before updating them. When refreshing
Fedora packages, update `FEDORA_REFRESH_EPOCH` and rebuild builder/runtime layers
together. Both package-install layers mount `security/image-policy.json` and a
deterministic projection of the complete `grype`, `image-license` and `gitleaks`
records from `security/exceptions.json` as read-only cache inputs. These inputs
do not enter the Fedora image layers. Image-policy or image-review changes
invalidate those layers; unrelated scanner-review changes do not change the
projection. CI caches retain separate main/PR and architecture namespaces. The
independent image audit still validates the complete current exception policy
against the exact exported image, including after package-layer cache reuse.

Repository-resolved packages are still mutable; cache invalidation is not a
package-repository snapshot or a guarantee that a later rebuild contains the
same versions. The exact exported image must pass the
[image security gate](image-security.md#fedora-package-refresh-and-review-caches).
Review changed package identities rather than restoring superseded exceptions
or treating a PR image's result as approval of a different main image.

Keep the pinned static OpenSSL build and maintained mediasoup patches current;
Cargo audit does not cover native code. Follow the
[native dependency notes](../vendor/README.md) and
[OpenSSL helper](../build/install-openssl.sh) rather than replacing them with
arbitrary system libraries.

Run the [container startup/migration smoke](testing.md#container-and-ci-checks)
before rollout. Use [performance testing](performance.md) for workload selection
and [development](development.md) for native build requirements.

## Limitations and operational caveats

- Email addresses are self-asserted login identifiers, not verified identity or
  a recovery channel. Email-based trust/recovery requires verification and mail
  delivery first.
- A room's secret flag hides it from public listings; it does not control
  admission. Configure password or registration requirements and invite-only
  admission as appropriate. Invite-only rooms hold participants without an
  existing Member-or-higher role for explicit moderator admission; the room's
  ordinary lobby rules still apply as well. A refused join names its reason (a
  password, registration, guests not allowed or a ban), so anyone who knows a
  room's ID learns that the saved room exists and what it requires.
- Access tokens are bound to the refresh session they were issued with, so
  logging that session out retires them: HTTP requests fail on the next call, and
  the account's open update streams and authenticated sockets are told to
  re-check at once, so those of the ended session close after one database
  check. A logout affects only its own session; other devices stay signed in.
  A 204 logout response follows server-side deletion. The private application
  journal records `Logout revoked session` when that deletion succeeds.
  Each refresh keeps a session for seven more days but never past 30 days after
  sign-in, when that device must sign in again; no access token outlives its
  session, so that end is not announced. Refresh-token replay outside the
  multi-tab race window revokes the token family, and a sign-in beyond the
  account's 32 live sessions ends its oldest; both tell the account's
  connections at once, as logout does. Password changes and saved-key recovery
  revoke existing tokens and active account connections.
- Reconnect replay remains bounded memory (300 entries / 256 KiB per room) and
  respects the current membership. Saved chat is separate PostgreSQL data:
  account-to-account PMs have 90-day retention, while persisted rooms default to
  public history Off and may opt into 1, 7, 30 or 90 days. Admitted newcomers can
  read retained public text history. Public files in a saved room are visible
  to their uploader and accounts holding its Member role or higher. In an
  ad-hoc room, signed-in participants can see files on messages they can read.
  Guest PMs remain ephemeral. Turning room history Off deletes saved public
  messages. Reducing retention deletes older messages.
  Plan database and backup capacity for the chosen retention. Deletion removes
  live database content, including reply excerpts, but earlier backups and WAL
  follow their own retention policies.
- Signed-in chat preferences, ignored accounts and saved-conversation read
  positions sync across devices. Guest-participant ignores are temporary.
  Device, layout, talk-mode and notification choices remain local to the browser.
- Contacts pair two accounts explicitly: one sends a request with the other's
  exact account identifier, and the other accepts it within 14 days. Removing a
  contact, declining a request or withdrawing one starts a 30-day cooldown for
  that pair: until 30 days after the removal, a new request from either account
  gets the usual answer but stores nothing, so the other account sees no
  request, and removing the pair again does not restart the period. A request
  that goes unanswered holds the pair the same way for 30 days from when it was
  sent. The period is fixed in the server, not a setting, so an accidental
  removal cannot be undone sooner.
- Private messages and SFU media are not application-layer end-to-end encrypted.
  DTLS/SRTP protects media hops, but the server terminates them and is inside the
  trust boundary.

## Private operational monitoring

Apply the separately owned [monitoring playbook](../ops/ansible/monitoring.yml)
with `scmon_enabled=true` on an already prepared production host. It installs
pinned Prometheus and node-exporter containers without changing the public
application, PostgreSQL or proxy. Prometheus listens only on `127.0.0.1:9090`,
node-exporter on `127.0.0.1:9100`; neither is proxied publicly. Scrapes use the
existing application bearer token through a private credential file. The
monitoring containers never receive the Docker socket or database credentials.
Prometheus has a 512 MB memory limit, 0.5 CPU quota, 15-day retention and a 1 GB
TSDB retention target; allow additional space for its WAL and active head block.
The playbook's own steps and both timers run the installed Ops executable
(`simplestchat-ops monitor ...`, described in the
[Ops guide](../ops/README.md#host-monitoring-and-database-logging)), so the host
needs a signed release first: any `release.yml` run for a signed revision
delivers the executable, staging alone is enough, and the playbook refuses
before any effect when it is absent.
The app scrape permits 15,000 series; HTTP and client instrumentation cap stored
series at 256 and 512 respectively and count discarded observations.
`TelemetrySeriesDropped` reports incomplete instrumentation.
Node-exporter has 64 MB and 0.1 CPU limits. Its host mount is read-only and its
collector list is explicit. See [Prometheus storage bounds](https://prometheus.io/docs/prometheus/latest/storage/)
and the [node-exporter textfile collector](https://github.com/prometheus/node_exporter#textfile-collector).

A hardened root timer samples fixed host/container/database/TLS/evidence signals
each minute and writes an atomic textfile. Docker inspection excludes environment
variables, command lines and log payloads. Database reads are aggregate statistics;
there are no user-row reads. Failed subsystems report explicit failure gauges;
`CollectorStale` detects a failed or stopped timer instead of treating its previous
snapshot as current. Release storage is measured without deleting any release or
incident evidence. Plan cleanup by listing retained revisions, preserving the
current and rollback releases and reviewing backup/evidence obligations first.

Operational incidents are stored separately from application migrations in the
root-owned PostgreSQL `operations` schema. Initial setup takes and checks a private
custom-format database backup, then creates schema version 1 transactionally.
The application and migration roles receive no access. The recorder polls firing
Prometheus rules, retains only fixed rule/severity/resource fields and the release
revision, and tracks first/last observation and resolution. Repeated snapshots
are idempotent. An incomplete Prometheus response cannot resolve existing
incidents. Resolved history is bounded to 30 days and the most recent 10,000 rows;
active incidents are retained. There is no external alert delivery configured.

Deploy the signed Ops executable that recognizes new rules before applying
`ops/ansible/monitoring.yml`. Confirm the rules are healthy in the private
Prometheus rules view and the collector timer is publishing fresh snapshots.

**API client errors.** `ApiClientErrorBurst` warns when matched API routes
return an estimated 100 or more responses in the `4xx` class over ten minutes
and the condition holds for two minutes. HTTP 408 and 429 have their own labels
and are excluded. To find the affected route templates and methods, use
`sum by (route, method) (increase(simplestchat_http_requests_total{job="app",route=~"/api/.*",status="4xx"}[10m]))`.
Compare with a healthy window, recent releases and authorized tests. This class
includes invalid requests, missing resources and expected access denials.
Record UTC times and aggregate counts when escalating persistent user impact.

**Registration throttling.** `RegistrationThrottlingBurst` warns when the
application returns an estimated 20 or more HTTP 429 responses to registration
POSTs in ten minutes and the condition holds for two minutes. The rule combines
instances and records one incident.

When it fires, check scrape and collector freshness, then compare registration
429s with successful registrations, login responses and worker or database
pressure in the same window. Check unrelated scanning separately with
`sum(increase(simplestchat_http_requests_total{job="app",route="unmatched",method="GET",status="4xx"}[30m]))`.
Compare with an earlier healthy window and any authorized test schedule.
The counters measure backend responses. They cannot identify callers.
Record UTC times, the release revision and aggregate counts in the incident.
If legitimate users are affected or registration pressure persists, escalate
to the operator while keeping registration rate limits in place.

**Refresh-token reuse.** `RefreshSessionFamilyRevoked` warns when the app commits
a session-family revocation after detecting refresh-token reuse. The app exports
one counter without account or session labels. Compare the UTC interval with the
committed revocation events in the private app journal. A delayed retry can reuse
an old credential, so review sign-in and session activity before attributing the
event. A concurrent refresh that preserves the session leaves this counter unchanged.

**Attachment access.** `simplestchat_attachment_downloads_total` counts responses
that passed the final authorization check. Its fixed `scope` labels are
`pending_upload`, `private_message` and `room`. Use them to distinguish the
owner of a pending upload, a private conversation participant and a signed-in
room viewer. A started response can end before the client receives the file.
`GuestAttachmentGrantRefused` warns on an observed increase in
`simplestchat_guest_attachment_grants_refused_total` over five minutes.
It records an admitted guest asking for a file grant. Repeated requests can
come from a single guest. No account, file or room identifier enters the alert.

**Signaling rejections.** `SignalingRejectionBurst` warns when the application
records an estimated 50 or more rejected WebSocket commands per rolling ten
minutes for ten consecutive minutes. It counts server dispatch outcomes across
all operations and instances. Check which operations increased using
`sum by (operation) (increase(simplestchat_signaling_operations_total{job="app",outcome="rejected"}[10m]))`.
Compare the same window with a healthy period, known tests, reconnects and
recent deployments. Check affected join or room workflows if the pattern persists.
The `room_action` label groups social and administrative commands. A rejection
can result from insufficient permissions, an invalid identifier or stale state.
Record UTC times and aggregate counts when escalating to the operator.

During database failure the recorder keeps up to 1,440 snapshots, each at most
64 KiB, in a root-only disk spool. It keeps the earliest and latest evidence when
that cap is exceeded and exposes a durable discarded-snapshot counter. Replay is
bounded per invocation; spool depth distinguishes backlog from a successful
individual database write. A database failure itself is retained, including when
a SQL commit succeeded but its response was lost. If the entire host is offline,
local recording cannot run. The external GitHub workflows retain their own evidence,
which the separate importer backfills after the host recovers, within the bounds
below. Same-host PostgreSQL history is not an off-host backup.

The separate `simplestchat-monitoring-external.timer` is opt-in. Set
`scmon_external_repository: OWNER/REPOSITORY` in the inventory before applying
monitoring; leave it empty to keep the importer stopped. Use the public repository
whose maintained availability and canary workflows actually check this host, with
`CANARY_ORIGIN=https://<scpub_domain>` and its reserved `CANARY_ROOM` configured.
There is no default upstream evidence source. A run's title must include the exact
configured HTTPS origin; the maintained workflows set that title from the same
`CANARY_ORIGIN` used by the checks. Other origins and older, unbound run titles
cannot establish coverage. Review the selected repository's workflow code before
trusting it; a title is an attribution contract with that code, not independent
proof of what an arbitrary workflow did.

The importer calls only GitHub's fixed HTTPS API, without a token, redirects or
an inherited proxy. A durable cadence guard permits at most eight requests per
invocation (normally at most 48 per hour), with bounded response sizes, timeouts
and rate-limit backoff. This shares GitHub's unauthenticated per-IP quota with any
other callers on that public IP. Applying the playbook validates and reloads the
Prometheus rules; neither application nor public proxy replacement is required.

Polling state records the configured repository and origin. Changing either, or
adopting legacy state that has no attribution, stops import instead of relabeling
historical evidence. Preserve the old state, spool and database records and plan
an explicitly reviewed evidence migration before enabling a different source.
Do not delete state to bypass this check. Missing external coverage remains
visible in the monitoring rules even when the optional importer is disabled;
local monitoring does not imply that external checks are configured.

Each completed run attempt has an immutable `(run_id, attempt)` record. Reruns
remain distinct. Actual required job steps must complete successfully: a green
outer workflow, empty job list, skipped setup or missing direct/TURN check cannot
be recorded as a successful probe. Failed media/readiness checks are distinct from
incomplete checks caused by setup or scheduling. The importer stores only fixed
results, step outcomes, timestamps and revision identifiers; it does not download
logs, artifacts, user records or credentials. The source revision identifies the
workflow code; `deployed_revision_at_import` identifies the release observed when
importing. Neither field proves which release was running throughout an earlier
probe. Job duration measures the job's execution, not incident downtime.

Backfill covers runs **created within the preceding 24 hours**, at most 200 runs
per workflow and the latest ten attempts per run. The API request budget prioritizes
current attempts, then fills historical gaps across later polls. Older reruns are
outside this window. Incomplete pages, API failures and pending attempts cannot
resolve a known failure; recovery requires a newer conclusive successful check
and a complete pull. Missing or setup-only checks remain explicitly incomplete.
`external_status.history_gap_since` records when polling missed more than the
backfill window; later healthy checks do not erase that historical gap. GitHub
may delay, drop or disable scheduled runs, so this is **not continuous or real-time
availability monitoring**. Coverage becomes stale after 30 minutes for readiness
or two hours for media; import freshness and incomplete coverage are separate
signals. Actual failure, missing/stale coverage, importer failure and spool loss
feed the existing private PostgreSQL incident recorder. No external notifications
or public administrative endpoint are added.

The additive private tables have their own `external_schema_version = 1`; setup
backs up the database before creating them, and reapplication checks required
columns, ownership and application-role exclusion. Existing complete backups from
before this extension remain restorable. If any extension tables are present,
restore verification requires the complete supported extension. External attempts
are retained for 30 days and at most the newest 10,000 rows; retention runs on each
successful replay. Two fixed workflow status rows preserve known failures and
coverage gaps even if individual attempts age out. These retained counts are not
all-time uptime statistics. During database failure, the importer keeps at most
144 private snapshots of at most 120 KiB each (about 24 hours at normal cadence),
replays at most four per invocation, and counts discarded snapshots durably. The
private report exposes that loss even if the discarded data never reached SQL.
The root-only importer has 128 MiB memory, a 20% CPU quota and a 90-second deadline.

Review incidents, observed duration, retained recurrence, release identifiers,
external attempts, coverage and local spool health in one private read-only report:

```sh
sudo /usr/local/libexec/simplestchat-public/simplestchat-ops monitor report
```

The JSON output is bounded to 50 incident rows and 50 external attempts. An incident's
`observed_duration_seconds` spans first observation through resolution (or now for
an active incident); check `recorderObservedAt` before trusting active duration.
`retained_recurrences` counts additional retained episodes for the same incident key,
not discarded history. `coverage=current` means evidence is fresh and complete;
check `latest_result` and `failure_since` to assess health. Report output remains
private operational metadata. If PostgreSQL is unavailable, the report fails
explicitly; inspect the private service journal and bounded spool health instead.

To inspect rollout and freshness without forcing another API poll:

```sh
sudo systemctl status simplestchat-monitoring-external.timer
sudo journalctl -u simplestchat-monitoring-external.service -n 20 --no-pager
sudo /usr/local/libexec/simplestchat-public/simplestchat-ops monitor report
```

The first timer invocation may need several polls to backfill one day. A manual
`systemctl start simplestchat-monitoring-external.service` obeys the same persisted
ten-minute budget. Do not clear its state/spool to bypass the limit or falsely
reset missing-history evidence. GitHub's public API documentation describes the
[workflow-run](https://docs.github.com/en/rest/actions/workflow-runs),
[attempt-job](https://docs.github.com/en/rest/actions/workflow-jobs) and
[rate-limit](https://docs.github.com/en/rest/using-the-rest-api/rate-limits-for-the-rest-api)
contracts used here.

Read incidents privately, without granting the web application access:

```sh
docker exec --user postgres simplestchat-public-postgres-1 \
  psql -X -h /run/simplestchat-postgres -U postgres -d simplestchat \
  -c 'SELECT rule, severity, resource, first_seen, last_seen, resolved_at, release_revision FROM operations.alerts ORDER BY last_seen DESC LIMIT 100;'
```

Use an SSH tunnel to view Prometheus; leave its unauthenticated administrative UI
bound to loopback. Rules cover scrape availability, sample freshness, saturation
refusals, worker deaths, database/container/host pressure, disk space, public
readiness, TURN health, certificate expiry, backup age and collector/recorder
health. Thresholds are operational starting points, not measured capacity claims.
Backup freshness counts completed release and optional nightly backup receipts
only after validating the receipt schema, private file ownership and permissions,
regular-file type, recorded size and dump SHA-256. A successful digest check can
be reused for up to 24 hours only while the path, recorded digest, device, inode,
size, modification time and change time remain unchanged. This establishes
integrity against the receipt; successful restoration remains separate evidence.
Install the opt-in [nightly backup timer](../ops/ansible/PUBLIC.md#maintenance-and-data)
for scheduling; its dumps remain local and need a separate off-host copy policy. Run the installed restore verifier
against an explicitly selected existing release attempt:

```sh
sudo /usr/local/libexec/simplestchat-public/simplestchat-ops release backup verify \
  --release-attempt release.REPLACE_WITH_RECORDED_ATTEMPT \
  --timeout-seconds 1200 --finalization-seconds 120
```

The attempt names a directory beneath `/srv/simplestchat-public/results`,
containing `database-before.dump` and `outcome.json`. Both budgets are required:
the finalization budget is positive and below the timeout, which is at most 1800
seconds; 1200/120 is an example, not a default. Its recorded SHA-256 must
match a private descriptor-based snapshot, and its release manifest must remain
available. The command takes the deployment workload lock, uses the running
PostgreSQL image by immutable local ID without pulling, and creates a unique
disposable container with no network, published ports, host data/socket mounts,
or attached application. It has a read-only root filesystem, no capabilities,
0.5 CPU, 512 MB memory without swap and a 256 MB temporary database filesystem.
Archives are capped at 64 MB; larger restores require reviewed resource limits.

The complete archive is restored in one transaction with ownership and ACLs
preserved, then checked against its recorded pre-upgrade `backupMigrations` ledger and the
reviewed release's checksums, required schema,
validated constraints/indexes, incident sequence/uniqueness and application role
privacy. Active and resolved incidents are retained. PostgreSQL
[pg_amcheck](https://www.postgresql.org/docs/18/app-pgamcheck.html) additionally
checks supported heap/TOAST structures and B-tree indexes; its structural checks
do not cover GIN indexes. Restoring their definitions still rebuilds them from
the restored data. The local role stubs have no login or production passwords;
this does not verify recovery of host secrets or a complete production cutover.
Each restore and structural check has a 120-second deadline. Existing backups
from before the operational schema was installed fail the current schema check.
Both app-only and maintenance release backups must include their recorded
pre-upgrade `backupMigrations` ledger. The verifier rejects a missing, empty or
invalid ledger and requires every recorded checksum to match the reviewed
release manifest; it never infers the backup schema from the target release.
The verifier currently accepts release attempts, not nightly dump paths.

Only successful restore, verification, container removal and snapshot removal
allow the command to update
`/var/lib/simplestchat-monitoring/restore-verified.timestamp`, clearing
`RestoreEvidenceMissing` on the next collection. Never update it by hand or after
an archive listing. Private command/error evidence and aggregate row counts remain
under `/var/lib/simplestchat-monitoring/restores/restore.*`; terminal output never
includes database rows. These small operator-created records have no automatic
deletion policy. A failed exercise leaves previous success evidence unchanged.
If forced process termination interrupts cleanup, a subsequent exercise refuses
to start while a labeled restore container remains. Inspect its recorded unique
name in `restore.json` and the exact `clinic.research.simplestchat.restore` label
before removing that container; never target the live PostgreSQL container.

### Logging and rollout order

Application logs default to JSON and include the release identity. They name a
room by an eight-character handle, the first eight lowercase hexadecimal
characters of the SHA-256 of its identifier, and a participant by its public
UUID. To find a room's lines, compute its handle with
`printf %s '<room id>' | sha256sum | cut -c1-8` (`shasum -a 256` in place of
`sha256sum` on macOS); `echo` would add a newline and change the digest. The
maintained public Compose template uses journald for the application, with a 4 MB
nonblocking Docker buffer. The monitoring playbook configures a persistent host
journal bounded to 256 MB, 15 days and a 2 GB free-space reserve. This includes
other host journal entries; check existing retention requirements before applying
on a shared host. Docker's nonblocking buffer can drop records under sustained
backpressure, and journald can suppress bursts. Neither is an audit-grade guarantee
of complete delivery. Bounded application warning families export occurrence and
suppression counters; inspect journal suppression notices as well.

For an existing deployment, apply monitoring first. Its explicit protected
`application-journal.enabled` marker asks the next verified application release
to change only application logging alongside the immutable image. The release
helper still verifies that the live configuration exactly matches disk before
constructing the candidate, permits only the reviewed logging delta, and restores
the original configuration during rollback. Do not manually edit the live Compose
file to change logging: that correctly triggers the configuration-drift gate.
There is one application replacement and no PostgreSQL or Caddy replacement.

The monitoring playbook installs the hardened certificate unit and enables the
relay's metrics through the installed Ops executable. The equivalent manual
action is `/usr/local/libexec/simplestchat-public/simplestchat-ops turn enable-metrics`.
This transaction checks the existing relay identity and binary support, backs up
the configuration, adds only the metrics listener settings, updates its protected
configuration digest and replaces the TURN container once. Auth, certificates and
public ports are preserved. It verifies TLS and the actual loopback-only 9641
listener with native allocation metrics, restoring the previous configuration and
relay on failure. Existing allocations are interrupted by this explicit replacement;
no room-idle wait is imposed. Future full relay provisioning must set
`scpub_turn_metrics_enabled=true` to preserve that configuration. Metrics never
enable username labels. `turn_total_allocations` is a current gauge; finished-session
traffic counters do not measure instantaneous in-flight bandwidth.

### Browser diagnostics and privacy

The Diagnostics checkbox opts the browser into reliability uploads and persists
that preference as `reliabilityTelemetry`. Reports have fixed typed names and
outcomes: no raw console output, exception text, room/account identifiers, chat
contents, credentials, SDP or candidate addresses. The client bounds pending
reports to 64 and batches to 16, flushes every ten seconds,
uses a five-second request deadline and does not retry failed uploads. Per-event
burst limits and dropped-event counts make loss visible. The server validates and
rate-limits this untrusted telemetry; it never affects admission or media control.

Copying a diagnostic summary is a separate user action. The preview contains UTC
generation time, build revision, coarse browser family, fixed events and relative
timings. Its temporary local reference rotates after 30 minutes and is not a
server lookup key. A user can review the summary before sharing it. Refreshing
the preview updates that snapshot; copying shares the exact visible preview.
Lifecycle/error history and routine media samples have separate bounded storage,
with 80 events and 32 grouped media samples, so ongoing media sampling cannot
evict join or reconnect outcomes. Retained-window
bounds and history-eviction counts distinguish a partial history from upload or
event-rate losses. Zero dropped or undelivered events does not establish that
the report covers the whole call.

Visible opted-in calls sample at low frequency (15 seconds) with bounded native
statistics requests. Unsupported/reset counters and silence remain unknown rather
than fabricated zeroes. First-video-frame timing begins at remote track attachment
and ends at the browser's first presented frame; it is not room-join latency.
Server transport quality and browser receipt/playback measurements describe
different stages and must not be substituted for one another.

Local media samples name their units and include the observed interval, media
kind and a temporary report-local stream label. The labels distinguish received
sources within one report; they do not identify another participant or correlate
with server logs. These fields are excluded from the anonymous upload envelope.
Local exports use version 2; anonymous uploads retain their version 1 contract.
At most 64 stream labels are allocated per report window. Further observations
have a null label and increase `unidentifiedStreamSamples`. History limits reset
with the local reference; dropped and undelivered event counters cover the page's
lifetime, as identified by `counterScope`.
Decoded frames per second are computed from observed counter intervals, not an
assumed timer cadence, and do not prove presentation or physical audibility.
Missing, ambiguous or reset observations remain unknown. Multiple sources and
browser scheduling can lengthen the interval between samples of one source.

The separate `call_join`, `call_admission` and `call_reconnect` events follow an
owned room attempt through received media. Each produces one terminal result,
using a 30-second observation window from the start of the join, admission or
reconnect attempt. Browser scheduling can delay recording that result. A presented video frame or decoded audio
progress with playback readiness can establish success; audio readiness does not
establish audibility at the physical output device. A settled empty producer
roster, user-disabled media, blocked autoplay, missing/unsupported evidence,
hidden tabs, failure and superseded attempts have distinct outcomes. Local
attempt numbers are not uploaded; they appear only in locally previewed diagnostics
that the user may choose to share. While an opted-in visible attempt is
pending, the existing sampler temporarily checks at one-second intervals using
the same four-native-request bound. Regular quality uploads retain their
15-second cadence.

Keep `X-SimplestChat-Proxy`, `Authorization`, `Cookie`, `Set-Cookie` and
`Sec-WebSocket-Protocol` headers, query strings and URL fragments out of custom
proxy and application monitoring logs. The supplied Caddyfile keeps access logging
disabled and deletes the complete `request` and `upstream_request` fields from
operational logs. Reverse-proxy warnings still report the upstream, duration
and failure. With the pinned proxy image available locally, run
`CADDY_TEST_ENGINE=docker node --test build/tests/caddy-log-privacy.test.mjs`
to verify the adapted logger and site settings offline.

The WebSocket subprotocol carries a short-lived, single-use upgrade ticket issued
through authenticated HTTP. It
remains a credential until consumed or expired; reusable access tokens are
rejected in the upgrade subprotocol.

Passkey login starts with an empty JSON object and no account lookup or credential
allowlist. The browser selects a discoverable credential; the server binds its
user handle and credential ID to the same account and verifies the assertion
against the locked current credential: the WebAuthn library requires user
verification for both registration and sign-in and refuses a signature counter
that does not advance, unless the authenticator always reports zero.
The retired email selector is rejected regardless of account state. Account
registration still reports duplicate email addresses, so it is the remaining
account-existence signal: each client address gets `REGISTRATIONS_PER_IP_PER_HOUR`
answers an hour (default 5), successful or not, and the rest are refused with 429.

Password sign-in and recovery-key redemption charge only failures, keyed by the
client address (an IPv6 /64) and the account together. A client address that
fails against one account three times waits one second before its next attempt,
doubling with every further failure to five minutes. A correct password clears
that record, and a record is forgotten an hour after its last failure. A refused
attempt answers 429 with `Retry-After`. There is no account-wide schedule: a
stranger who knows an email address cannot lock its owner out, and guesses spread
over many addresses are bounded only by each address's own delays, the per-address
request limits and the password lane, not by a per-account counter.
`AUTH_REQUESTS_PER_ACCOUNT_PER_MINUTE` applies only to signed-in password checks.

New passkeys request `residentKey: required` and `requireResidentKey: true`, without
restricting authenticator attachment or password-manager choice. The pinned
WebAuthn library's discoverable verifier is reused with an explicit modal browser
policy; signature, challenge, origin, RP and user-verification checks stay intact.
Unsigned browser residency hints are never authorization evidence. Existing
discoverable credentials continue to work; nonresident credentials cannot sign in
through this flow. Before upgrading an installation that must retain such accounts,
validate an alternate sign-in method or a discoverable replacement. There is no
public legacy lookup fallback.

The Account screen lists passkey record identifiers and registration dates and
supports adding backup passkeys, replacing or removing keys, and generating a
saved recovery key. Every management action requires a fresh current-password
check or a one-use passkey assertion bound to the account, authentication version
and exact operation. Ordinary proof and backup enrollment ceremonies expire
after 60 seconds. The account is limited to ten passkeys; replacement remains
available at that limit because the final count does not increase.

For a passkey-only account, choose **Replace** beside the key being changed.
Verify with a working passkey, save the newly displayed recovery key, acknowledge
that it is saved, then choose **Create replacement passkey**. A password is not
required. Preparation replaces any previous recovery key and grants five minutes
to save it and complete registration. Add excludes every existing credential;
Replace excludes the other credentials but allows the selected key to be
replaced in the same password manager, using the same account user handle.

The saved recovery key protects against a password manager overwriting its local
credential before the server receives the new registration. The server keeps
the old credential until it verifies the new one, then inserts the replacement,
deletes the selected record and revokes all sessions in one transaction. Finish
also checks that the prepared recovery key is still current. A failed ceremony
does not confirm replacement, and cancellation does not restore an earlier
recovery key. Keep the displayed key: if the provider already overwrote the old
credential, use **Recover with a saved key** to establish a password and regain
access. Lost responses require checking the current account state rather than
assuming the mutation rolled back.

Removal must leave a password or another passkey and atomically revokes all
sessions. A recovery key alone does not permit removing the last direct sign-in
method. Recovery secrets are shown once and only their hashes are stored.
The removal confirmation presents its own verification controls and defaults to
the current password when one is available, so an unavailable passkey does not
block its replacement. Verification precedes removal; only the server's
successful response confirms deletion.
Cancelled ceremonies and lost mutation responses must not be reported as
confirmed changes; the UI asks for a reload when the server outcome is unknown.
If the only passkey is already unavailable, use another working sign-in method
or a previously saved recovery key. A signed-in session by itself is insufficient
to replace credentials or issue a new recovery key.

### Administrator initialization of missing recovery keys

`simplestChat issue-account-recovery` is a privileged operator action for an
account owner who has explicitly authorized recovery and whose identity the
administrator has established independently. Knowing an email address is not
authorization. It is a mode of the server binary, run where the database is,
with the deployment's own database settings; there is no public administrator
recovery endpoint. It initializes only missing keys and refuses to replace an
existing recovery key.

Prepare a new private local directory and name each exact, lowercase account
email. On the prepared host the application container already holds the
binary and its settings:

```sh
mkdir -m 700 "$HOME/account-recovery"
ssh -T deployment-host \
  sudo docker exec -i simplestchat-public-simplestchat-1 \
  /app/simplestChat issue-account-recovery --email owner@example.com \
  > "$HOME/account-recovery/keys.json"
```

Repeat `--email` to initialize up to twenty accounts atomically. An address is
at most 255 bytes, lower case, with one `@` and no blank or control character,
and no address may be named twice; anything else is refused before the
database is contacted. Standard output carries only the keys, as
`{"accounts": [{"email": ..., "recoveryKey": ...}]}`; redirect it to a private
file and never to a terminal or log. The keys are written out completely
before the database is asked to store their SHA-256 digests, so a lost answer
cannot leave an account with a key nobody holds. Raw keys never enter command
arguments, SQL or diagnostics.

Every requested account must exist and have no saved recovery hash. One
transaction locks the rows in stable ID order, requires that exact set, and
checks its update count before commit; it changes only the recovery hash and
update timestamp. Passwords, passkeys and sessions remain intact. One fixed
line on standard error says how the run ended:

- `account_recovery_issued` (exit status 0): the commit is confirmed. Deliver
  the saved keys to their verified owners through a private channel; use the
  existing recovery flow to establish a working sign-in method.
- `account_recovery_refused_nothing_changed` (status 1): the selection was
  invalid, the database could not be used, an account is missing or already
  has a key, or the update did not reach every account. Nothing was stored;
  discard any keys that were written out.
- `account_recovery_unconfirmed_keep_the_keys_no_automatic_retry` (status 1):
  the commit's outcome is unknown. Keep the private file: the database may
  already have committed. An administrator must compare the SHA-256 digests of
  the saved keys with the exact accounts through a read-only database check
  before deciding how to proceed.

The command has no replacement or retry mode. Run its tests with the
PostgreSQL tools from the [database test setup](testing.md) on `PATH`:

```sh
cargo run -q -p xtask -- test-env \
  cargo test --locked --lib recovery_issuance -- --include-ignored --test-threads=1
cargo run -q -p xtask -- test-env \
  cargo test --locked --test recovery_cli -- --include-ignored --test-threads=1
```

Two offline tests hold the selection rule to 51 recorded judgments of the
helper this replaced and the written document to the stored digests; two more
run the real binary against malformed command lines, invalid selections and an
unreachable database. Five database tests cover successful initialization,
refusal unless every account is eligible, rollback of an update that misses an
account, a commit that fails, and the binary end to end.
