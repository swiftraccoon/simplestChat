# Public test deployment

This opt-in deployment adds HTTPS, persistent PostgreSQL, and a guest-accessible
`lobby` to the [prepared Debian VPS](README.md). Build and retain the application
images first; `scbench_revision` must identify their verified manifest. Deployment
reuses that exact application image and pinned PostgreSQL/Caddy images.

This is the initial/full-maintenance workflow. For routine same-schema updates,
use [prebuilt app-only releases](RELEASES.md), which keep the database and proxy
running and do not rebuild on the live VPS.
For a move to another VPS, use the [migration controller](MIGRATION.md), which
automates preparation, verified data transfer, cutover and source retirement.

## Publishing a Caddy release ahead of its official image

When an upstream stable binary is available before its official Docker image,
`build/caddy-image.Dockerfile` installs the exact upstream binary on the
checksum-pinned official base. It pins separate AMD64/ARM64 archive hashes and
preserves the upstream command, directories, environment and `NET_BIND_SERVICE`
file capability. Both targets must report the selected version and validate the
repository's Caddyfile before publication. The build context contains only the
recipe and public Caddyfile; deployment secrets never enter this image.

The current binary pins are from
[Caddy 2.11.7](https://github.com/caddyserver/caddy/releases/tag/v2.11.7).
Both archive digests match the release metadata and published SHA-512 checksums;
their Sigstore signatures are checked against the upstream release workflow.
Review those identities and the full release notes when updating the recipe.

After committing and pushing the reviewed recipe to `main`, explicitly dispatch:

```sh
gh workflow run caddy-image.yml --ref main
```

The publisher runs on one free runner, validates both architectures, publishes
`ghcr.io/swiftraccoon/simplestchat-caddy`, and attests the exact image index,
revision, recipe and Caddyfile hashes. It does not run on ordinary pushes or
modify a deployment. Its `caddy-release-<revision>` artifact contains the
immutable `tag@sha256` selector. Check the workflow's terminal success and the
GitHub attestation before selecting that digest for deployment:

```sh
gh attestation verify oci://ghcr.io/swiftraccoon/simplestchat-caddy@sha256:REVIEWED_DIGEST \
  --repo swiftraccoon/simplestChat \
  --signer-workflow swiftraccoon/simplestChat/.github/workflows/caddy-image.yml \
  --predicate-type https://github.com/swiftraccoon/simplestChat/attestations/caddy/v1 \
  --source-ref refs/heads/main --source-digest FULL_REVIEWED_REVISION
```

The package must permit anonymous pulls before using it in public deployment;
new GHCR packages default to private. Keep the image digest in
`scpub_caddy_image`, the production-container fixture and the CI Caddy selector
in sync. Deployment accepts only the official Caddy repository or this exact
project package, with a complete digest in either case. Apply a proxy image
change through the full-maintenance workflow below; an app-only release leaves
the proxy image unchanged. Return to an authenticated official image when its
matching stable tag becomes available.

## Prepare configuration

Add these host variables to your ignored `inventory.local.yml`:

```yaml
scpub_enabled: true
scpub_domain: chat.example.com
scpub_announce_ip: 192.0.2.10
scpub_registration_enabled: false
```

Replace the example domain and reserved address with your domain and the VPS's
public IPv4 address. Point DNS at the VPS before deployment. Allow TCP 80/443,
UDP 443, and one UDP port per media worker from 40000 (40000–40002 on a 4-vCPU
host; `RTC_PORT_END` in the rendered `app.env`) through your provider firewall.
HTTP port 3000 stays loopback-only; PostgreSQL uses a private Unix socket, not a
published TCP port. Do not publish Caddy's administrative port.

Passkeys use `scpub_webauthn_rp_id`, which defaults to `scpub_domain`. When moving
an existing site to a subdomain, retain its original RP ID to preserve enrolled
passkeys: for example, use `scpub_domain: next.chat.example.com` with
`scpub_webauthn_rp_id: chat.example.com`. The RP ID must be the site hostname or a
registrable parent domain, as required by [WebAuthn](https://www.w3.org/TR/webauthn-3/#rp-id).
Preflight rejects malformed names and suffixes that do not end at a domain-label
boundary; browsers also enforce public-suffix restrictions. HTTP/WebSocket and
WebAuthn origins remain the single new HTTPS origin. Apply hostname changes through
full maintenance; changing the RP ID would require enrolling new passkeys, and
host-bound sessions require signing in again at the new hostname.

Sizing follows the host's facts: the app gets all but one vCPU, up to 64 media
workers, and the memory beyond a quarter (at least 1 GiB) kept for PostgreSQL,
Caddy, TURN and the system. `MAX_CONNECTIONS` starts from reference workload
estimates, including 175 webinar viewers per worker, then accounts for the
application memory budget and advertised network port. `MAX_ROOMS` follows the
connection limit, with a minimum of 64; room membership is capped at 10,000.
The expressions in `group_vars/benchmark_hosts.yml` carry the same arithmetic as
`load_test capacity suggest`, and both configuration playbooks refuse sizing
outside what that model accepts. These are planning estimates from reference
measurements, not measured capacity for your host or a guarantee that runtime
CPU admission guards prevent memory or network exhaustion.

`group_vars/benchmark_hosts.yml` holds the defaults; set any of `scpub_app_cpus`, `scpub_media_workers`,
`scpub_app_memory_mib`, `scpub_max_connections`, `scpub_max_rooms`,
`scpub_max_participants_per_room` or `scpub_max_broadcasters_per_room` in the
inventory to override one (for example `scpub_media_workers: 2` behind a
firewall you cannot change that opens only UDP 40000–40001). Compose publishes
the range itself; a host needs no firewall rule of its own for it.
`load_test capacity suggest --vcpus N --memory-gib M --port-mbps P`
previews the defaults for the same host facts and port, and the server logs its
sizing at startup. Explicit inventory overrides remain operator policy. A
128-vCPU, 256-GiB host with a 40-Gbit/s port, for example, still receives at most
64 media workers and a 10,000-member room limit; adding CPUs does not remove
those implementation limits. Measure the intended workload before increasing
admission limits.

The reserve itself is a setting (`scpub_reserved_cpus` 1, a
`scpub_reserved_memory_share` of 0.25 with at least
`scpub_reserved_memory_min_mib` 1024), and the services in it get ceilings that
grow with it: PostgreSQL half of the reserve within 1–4 GiB
(`scpub_postgres_memory_mib`, `shared_buffers` a quarter of that), Caddy an
eighth within 256 MiB–2 GiB (`scpub_caddy_memory_mib`), each with the reserved
CPUs. TURN's capacity follows `scpub_port_mbps` (1000; set the port the
provider sells, since a virtio interface does not report its speed):
Coturn interprets `bps-capacity` and `max-bps` as **bytes per second**.
`bps-capacity` is half the port because a relay carries every stream twice
(62,500,000 bytes/s, or 500 Mbit/s, on a 1-Gbit/s port),
`total-quota` matches `MAX_CONNECTIONS`, the relay port range grows with it,
and `max-bps` defaults to 500,000 bytes/s (4 Mbit/s) per session per direction.
`scpub_max_users` and `scpub_max_persisted_rooms` (100 each) are policy, not
capacity.

The addresses follow the host's default routes: `scpub_announce_ip` is the
IPv4 default (the IPv6 one on an IPv6-only host) and `scpub_announce_ipv6` the
IPv6 default beside it, so a dual-stack host announces both, the project
network carries IPv6 natively (`scpub_ipv6_network`, a private range Docker
translates to the host's address). The managed TURN playbook requires a public
IPv4 primary address and can add an IPv6 listener; IPv6-only TURN is rejected
before preparation or activation. Direct application media supports an IPv6-only
host independently of that relay limitation. The inventory
overrides either; an empty `scpub_announce_ipv6` keeps a host IPv4-only. Adding
or changing an announced address is an identity change: the maintenance
release refuses such a candidate, so apply it with `public.yml`.

The provider's monthly transfer allowance is not visible from inside the host:
set `scpub_transfer_allowance_tb` (and `scpub_transfer_reset_day` when the
billing period does not start on the first). The monitoring collector totals
the default interface's traffic per period in both directions, which is how
providers usually count, and `TransferAllowanceNearlyUsed` fires at 80 % and
`TransferAllowanceExhausted` at 100 %. `load_test capacity suggest
--included-egress-tb N` says what an allowance carries in participant-hours;
for most hosts that, not CPU or the port, is the sustained-use ceiling.

From the project root, using the controller environment from the setup guide:

```sh
ANSIBLE_CONFIG=ops/ansible/ansible.cfg \
  ops/ansible/.venv/bin/ansible-playbook \
  -i ops/ansible/inventory.local.yml ops/ansible/public.yml
```

This prepares directories, generates secrets once, renders configuration, pulls
missing pinned dependency images, and installs commands. It does not start the
public service. The public project must be stopped when applying configuration.
Do not print resolved Compose configuration: it contains secrets.

The playbook installs nothing beside the Ops executable in
`/usr/local/libexec/simplestchat-public` and removes the retired Python release
helpers a host may still hold there or in `/usr/local/libexec/simplestchat-bench`,
each by the path its "Remove the retired Python release helpers" task lists;
no release installs any of them. To remove only those files from a running
host, select that task's tag: the run gathers facts, performs the
unfinished-release check and the removal, and nothing else, so the public
project keeps running:

```sh
ANSIBLE_CONFIG=ops/ansible/ansible.cfg \
  ops/ansible/.venv/bin/ansible-playbook \
  -i ops/ansible/inventory.local.yml ops/ansible/public.yml \
  --limit public_vps --tags retired-helpers
```

The image comes from the host's own build of `scbench_revision` by default. To
apply configuration changes with the image CI tested instead, stage it while
chat is live (`release.yml` with `scpub_release_deploy: false`; see
[stage-only releases](RELEASES.md#stage-while-chat-stays-online)), stop the project,
and pass the same revision as
`-e scpub_release_revision=<rev> -e scbench_revision=<rev>`: the playbook then
selects the staged image, checks its revision label, and the launcher below
starts it. Every release rewrites the host's `images.json` with the revision
and image it started, so once that file names anything but the host's own
build of `scbench_revision`, a run without both inputs stops before changing
anything: name the running release or a newly staged one.

## Query statistics and slow queries

PostgreSQL runs with `pg_stat_statements` preloaded (`track=all`,
`track_io_timing=on`) and logs statements slower than 500 ms. Both
`log_parameter_max_length=0` and `log_parameter_max_length_on_error=0` explicitly
suppress bound parameter values in ordinary and error logging. These settings
do not redact literals embedded in SQL text or every server error message; keep
database logs private. See the [PostgreSQL logging controls](https://www.postgresql.org/docs/18/runtime-config-logging.html#GUC-LOG-PARAMETER-MAX-LENGTH).

An existing database can apply these two limits without restarting any service:

```sh
cd ops/ansible
.venv/bin/ansible-playbook -i inventory.local.yml --limit YOUR_HOST database-logging.yml
```

The playbook copies nothing to the host: it runs the installed Ops executable
(`simplestchat-ops database logging disable`) and refuses a host that no signed
release has delivered it to. The command holds the shared workload lock,
identifies the current PostgreSQL container by its full ID, and reads only the
two relevant `pg_settings` entries.
It issues separate fixed `ALTER SYSTEM` statements, requests a configuration
reload, then verifies both effective values, their sources and the absence of a
pending restart in fresh sessions. Already explicit zero values require no
change. Contradictory command-line settings or session/role/database overrides
in the verification connection are refused; resolve those through the reviewed
configuration workflow. Verification connects as `postgres` to `simplestchat`;
it does not inspect overrides attached to other roles or existing application
sessions. Each attempt retains root-private command evidence and
`outcome.json` under
`/srv/simplestchat-public/results/database-logging.*`. An interrupted partial
application is safe to repeat after inspecting that evidence. This operation
does not query account/profile data or remove previously retained log contents.

Read the heaviest queries from the container as the operator (the app role has no access):

```sh
cid=$(docker ps -q --filter name=^simplestchat-public-postgres-1$)
docker exec --user 999:999 "$cid" psql --host /run/simplestchat-postgres --username postgres \
  --dbname simplestchat --command "SELECT calls, round(mean_exec_time::numeric, 2) AS ms,
  rows, left(query, 100) AS query FROM pg_stat_statements ORDER BY total_exec_time DESC LIMIT 20"
docker logs --since 24h "$cid" 2>&1 | grep 'duration:'
```

`SELECT pg_stat_statements_reset()` starts a fresh window. A new host gets the
extension from the init SQL; the 2026-09-28 host was switched by hand with
`ALTER SYSTEM SET shared_preload_libraries = 'pg_stat_statements'`, a container
restart (about ten seconds without the database) and `CREATE EXTENSION`.

Registration is off by default; guests can still join the lobby, and any
account can hand out registration invite codes (Account → Invite someone to
register). Opting into
registration permits at most 100 total accounts, including the owner. Email
addresses are not verified. Treat this as a public test site, not an invitation
to store sensitive information.

## Deploy explicitly

On the VPS, start the deployment independently of your SSH session:

```sh
sudo systemd-run --unit=simplestchat-public-deploy \
  --property=Type=exec --property=RuntimeMaxSec=900 \
  --property=TimeoutStopSec=90 \
  /usr/local/bin/simplestchat-public-deploy
sudo journalctl -fu simplestchat-public-deploy.service
```

The launcher validates Caddy, starts the private database, applies the packaged
SQL migrations, and checks their source checksums. A separate database role runs
migrations; the normal application cannot alter the schema.

The proxy remains stopped while registration is temporarily enabled on the
private backend to create the owner and lobby. The launcher restores the
inventory's registration policy before starting Caddy. Repeated deployment
preserves existing owner credentials and lobby settings.

The owner and lobby are created by the signed Ops executable
(`simplestchat-ops release seed-lobby`, described in
[the Ops README](../README.md#lobby-seeding)), so the launcher refuses to start,
before it changes anything, on a host that lacks
`/usr/local/libexec/simplestchat-public/simplestchat-ops`. Any signed
[`release.yml` run](RELEASES.md#stage-while-chat-stays-online) delivers it;
staging alone is enough.

Owner login credentials are retained in `/etc/simplestchat-public/owner.json`,
readable only by root (`0600`). Retrieve them privately; never paste them into
logs, issues, or the repository. The owner email is `owner@<your-domain>`.

Each attempt retains its outcome and bounded logs under
`/srv/simplestchat-public/results/deploy.*`. Starting the systemd job is not proof
of success: inspect its exit status and `outcome.json`, then verify HTTPS. If an
attempt fails or times out, inspect retained containers and logs before retrying;
do not delete migration evidence to bypass a failed deployment.

## Verify and operate

Open `https://chat.example.com` in your browser. For a bounded protocol check,
run from your checkout with the pinned Rust toolchain:

```sh
cargo run --locked -q -p simplestchat-ci --features public-smoke -- public-smoke --origin https://chat.example.com --room lobby
```

This joins two guests and **writes one public test message**, then leaves and
closes both connections. It checks trusted HTTPS, assets, private-endpoint denial,
and WebSocket text delivery. It does not use a camera or microphone or validate
media, browser rendering, or capacity. Run it only against your own test site.
The private `results/public-smoke.<UUID>/summary.json` records observations; the
CLI exit status also requires final artifact closure and deadline/signal fences.
See [the supported smoke domain](../../docs/testing.md#manual-public-protocol-smoke).

The root-only Compose wrapper always selects this project's private configuration:

```sh
sudo /usr/local/bin/simplestchat-public ps
sudo /usr/local/bin/simplestchat-public logs --tail 100 simplestchat caddy
```

TURN is opt-in; see the managed relay below. Direct and relayed media still need
checks from real browsers and networks. The sizing derived from the host is a
starting point, not a measured guarantee: `load_test capacity run` measures it.

## Managed TURN on the same VPS

Set `scpub_turn_enabled: true` in the ignored inventory. The host must already
serve trusted HTTPS and have a staged app-only release matching its running
image. Allow inbound UDP/TCP 3478 and TCP 5349 at the provider firewall. The relay
uses the configured public addresses and accepts peer destinations only on
those addresses. Its UDP allocation range starts at 49160 and grows with
`scpub_turn_total_quota`, ending at most at 65000. The rendered relay ports
communicate with the media server on the same host; they do not need public
inbound firewall access.

Prepare and start the separate, checksum-pinned coturn 4.18.0 project:

```sh
ANSIBLE_CONFIG=ops/ansible/ansible.cfg ops/ansible/.venv/bin/ansible-playbook \
  -i ops/ansible/inventory.local.yml ops/ansible/turn.yml --limit public_vps
```

Preparation does not change the application's advertised ICE servers. It
generates a dedicated secret, copies and validates Caddy's hostname certificate,
starts the unprivileged relay with resource limits, and installs an hourly
certificate timer. The timer selects a validated certificate/key pair together
and sends SIGUSR2; active allocations are retained. Configuration preparation
requires the relay to be stopped, but the application and HTTPS remain running.
Serialize this operation with releases and other host maintenance.

The address and listener check, the secret, the certificate steps, the timer
and the activation run the installed Ops executable (`simplestchat-ops turn
check-listeners|prepare-secret|prepare-certificate|refresh-certificate|activate`,
described in the [Ops guide](../README.md#relay-certificate-metrics-and-activation)),
so the host needs a signed release first: any `release.yml` run for a signed
revision delivers the executable, staging alone is enough, and the playbook
refuses before any effect when it is absent. The playbook copies no helper
module to the host.

Verify authenticated allocations externally over UDP, TCP and trusted TLS, then
enable the relay for clients:

```sh
ANSIBLE_CONFIG=ops/ansible/ansible.cfg ops/ansible/.venv/bin/ansible-playbook \
  -i ops/ansible/inventory.local.yml ops/ansible/turn.yml --limit public_vps \
  -e scpub_turn_activate=true
```

Activation first refreshes the certificate and requires the relay to present
it. It then waits up to ten minutes for active rooms, backs up the database
and replaces only the application with the **same image**, adding the three
reviewed TURN environment values. PostgreSQL and Caddy stay running. The
replacement is the ordinary app-only deployment of the selected release, with
its release journal, readiness checks and bounded rollback. The step may run
for up to 33 minutes, most of it the wait for rooms and the time reserved for
a rollback. Evidence is retained in two directories:
`/srv/simplestchat-public/results/turn.*` for the relay check and the verdict
of the whole activation, and `results/release.*` for the replacement, whose
`outcome.json` says `"action": "activate"`. Inspect both; starting a systemd
unit is not proof of success. Repeated activation of the same settings does
not restart the app. An environment that already has any `TURN_` line that
differs is refused: secret rotation is separate maintenance.

The relay permits four allocations per credential; its total allocation quota
defaults to `MAX_CONNECTIONS`. The default per-session ceiling is 500,000
bytes/s (4 Mbit/s) per direction, and the aggregate ceiling is 62,500,000
bytes/s (500 Mbit/s) on a 1-Gbit/s port. Inventory can override both ceilings.
These limits bound relay use; they are not measured capacity.
Credentials expire after one day. Networks allowing only outbound TCP 443 still
need a separate relay address on that port: this VPS uses it for HTTPS.

Check certificate renewal with
`systemctl status simplestchat-turn-certificate.timer` and inspect the matching
service journal for failures. Keep `scpub_turn_enabled` in inventory so later
full maintenance preserves the relay settings. Protect `/etc/simplestchat-turn`
alongside the other private configuration; it contains the shared secret and a
copy of the TLS private key.

## Maintenance and data

### Proxy configuration changes

The proxy reads the maintained [Caddyfile](../../Caddyfile) through a read-only
bind mount. After changing it, apply it to the running proxy without stopping
anything:

```sh
cd ops/ansible
.venv/bin/ansible-playbook -i inventory.local.yml --limit YOUR_HOST proxy-config.yml
```

The playbook validates the candidate with the exact pinned proxy image (offline,
unprivileged, with a placeholder proxy secret), writes the live file in place
(a renamed temporary file would leave the old inode mounted in the container),
reloads Caddy through its loopback admin endpoint, and then checks that a
response the proxy answers itself (`/metrics`, 404) carries the maintained
content security policy. The policy is a default (`?Content-Security-Policy`):
on application responses the backend's own policy is what browsers receive.

The playbook leaves `/etc/simplestchat-public/browser-assets-installed.json`
unchanged; that receipt records the Caddyfile digest that browser-asset
retention was installed with. Until it matches the live file again,
"Browser asset proxy configuration changed; use explicit maintenance" stops
app-only and maintenance releases, and the browser-asset upgrade is refused
once retention is installed. On such a host only the
"Record the installed reviewed proxy capability on initial provisioning" task
rewrites the receipt. It runs only as part of a full `public.yml` run, whose
"Require the public project to be stopped before editing its configuration"
check fails while any `simplestchat-public` container runs. Before the next
release, therefore, stop the public project as described below, apply
`public.yml` (it reinstalls the Caddyfile and records the receipt), and run
the deployment command again.

A release that also removes a deployment secret and adds migrations has one
working order. The release that replaced JWT access tokens with opaque session
handles is one: it drops `jwt_secret` and adds migrations 037 and 038.

1. Push the revision and follow its hosted CI to green; the maintenance release
   below needs that run's signed application and Ops artifacts.
2. Apply `proxy-config.yml` as shown above.
3. Announce downtime and stop the public project with the command below.
4. On the host, delete the `jwt_secret` entry from
   `/etc/simplestchat-public/secrets.json`. Keep the file root-owned with mode
   `0600` and leave the six remaining 64-hex values untouched: `public.yml`
   accepts exactly those six names and stops with "Operational precondition
   failed" while any other key is present.
5. Run `public.yml` naming the release the host was running, exactly as
   [preparing the configuration](#prepare-configuration) for a CI-tested image:
   `-e scpub_release_revision=<running rev> -e scbench_revision=<running rev>`.
   Without both inputs the playbook refuses to replace the recorded release:
   the inventory's provisioning image cannot serve a database migrated past
   it. The run reinstalls the Caddyfile and records the browser-asset receipt,
   without which the maintenance release is refused. Then recreate the application
   from that configuration, `sudo /usr/local/bin/simplestchat-public up -d
   --no-build --pull never`, rather than with the
   [explicit deployment command](#deploy-explicitly): that command needs
   the revision's source tree under
   `/srv/simplestchat-bench/sources`, which routine releases never install,
   and the maintenance preflight requires every running service to match the
   configuration on disk. Until the next step installs the new image, the old
   one runs without a JWT secret, so account sign-in is unavailable.
6. Run [the maintenance release](RELEASES.md#schema-and-configuration-changes-the-maintenance-release)
   for the migrations with both signed artifacts from step 1. Staging delivers
   the signed Ops executable itself, so no helper needs reconciling. If its
   native launcher fails after the
   migrations, inspect the retained evidence and finish the selected
   deployment with the [explicit deployment command](#deploy-explicitly), as
   RELEASES.md describes; the maintenance run has already published the
   configuration and the new revision's source tree. When the fix is a file
   that `public.yml` installs (the launcher is one), first stop
   the project with the command below, because the failed launcher leaves
   the database running, and rerun `public.yml` with both inputs naming the
   new revision before the deployment command.
7. Make fresh signed Ops and server selections before the next four-case
   maintenance fixture run ([the testing guide](../../docs/testing.md#optional-maintenance-prerequisite-experiments)):
   its migration pins moved with 037 and 038.

Before base-host provisioning, image builds, private benchmarks, or public
configuration changes, announce downtime and stop the entire public project:

```sh
sudo /usr/local/bin/simplestchat-public stop --timeout 60
```

The automation refuses to compete with a running public project; it does not
stop users' sessions automatically. Finish maintenance, apply `public.yml` when
needed, and run the explicit deployment command again. This is a maintenance
deployment, not a rolling upgrade. Sizing and other `app.env` changes that keep
the secret and identity lines need no `public.yml` run: a maintenance release
([the direct maintenance playbook](RELEASES.md#schema-and-configuration-changes-the-maintenance-release)) re-renders the
file from the host's facts and installs it with the image. A validated settings
change can reuse the selected image; unchanged image and settings are rejected
before interruption.

Persistent data lives under `/srv/simplestchat-public`: `postgres` contains the
database, and `caddy-data`/`caddy-config` retain certificate and proxy state.
Protect `/etc/simplestchat-public` as well; it contains credentials and secrets.
Never use `down --volumes` or Docker pruning as a maintenance shortcut.

Deployment creates a custom-format database dump under `backups/initial.*.dump`
after migrations and lobby setup. These are local snapshots, not scheduled or
off-site backups, and are not a pre-upgrade rollback point. Before updating an
existing site, take an independent database backup and provider snapshot; copy
backups off the VPS through a protected channel and test restoration.

A nightly local dump is a separate opt-in. Set `scpub_backup_enabled: true` in
the ignored inventory and apply [backup.yml](backup.yml). The playbook requires
the signed Ops executable and installs the `backup-nightly.sh` wrapper, systemd
service and timer. At 04:00 UTC the timer invokes the wrapper, which runs
`simplestchat-ops backup nightly` under the same workload lock as releases and
benchmarks, then calls `simplestchat-ops backup cleanup` on exit.
An active or unfinished operation blocks a new backup. The command clears only
recognized private stale partials, reserves twice the current database size plus
1 GiB, bounds `pg_dump` inside the database container, and validates the archive
with `pg_restore --list`. It then flushes the dump, renames it, flushes the
parent directory, and durably publishes its receipt. The receipt contains size,
SHA256, completion time, the exact PostgreSQL image and applied migration ledger.
The live-size reserve is a conservative estimate, not a guarantee against later
filesystem growth.

`scpub_backup_keep_days` accepts integers from 1–3650 (default 14), and
`scpub_backup_keep_at_least` accepts integers from 1–365 (default 3). Pruning
retains the newest verified archives and removes older eligible pairs only after
a new successful archive. Private nightly command logs share the age limit.
Release evidence is separate and is never automatically pruned. The collector
requires current receipt schema, a regular root-owned 0600 receipt and dump,
matching size and SHA256, and a valid completion time before reporting backup
freshness. It reuses a verified digest for at most 24 hours while the file's
identity, size and modification/change timestamps remain unchanged, checking
ownership and permissions on every collection. Changed files are hashed again.
An archive listing does not advance restore-drill freshness.

Normal failure cleanup removes the worker's own partial dump. The wrapper has an
EXIT cleanup trap; startup also checks for stale partials. An abrupt termination
retains `operation=nightly_backup` in the canonical ownership journal. Its cleanup
command may clear only that operation after the recorded same-boot safety deadline
(eight minutes) or a reboot, while holding the shared lock. This allows the bounded
daemon-side dump to finish before other work is admitted:

```sh
sudo /usr/local/libexec/simplestchat-public/simplestchat-ops backup cleanup
```

Local dumps cannot survive loss of the VPS. The separate, explicit
[encrypted offsite backup workflow](BACKUPS.md) uploads these exact archives and
schedules isolated restore drills. It requires a destination, pinned SSH host
keys and private credentials supplied by the operator; no remote repository is
silently created or selected.

Application SQL migrations run only during explicit deployment. PostgreSQL
major-version upgrades, database rollback and secret rotation remain explicit
maintenance operations. Local and encrypted offsite scheduling are separate
opt-ins; neither restores data into the running application database.

## Host security updates and network assumptions

### SSH access and link-local name resolution

A fresh provider image usually leaves `PasswordAuthentication yes` in a cloud-init
drop-in and answers LLMNR on every interface. Once the inventory's key login works,
apply the maintained hardening:

```sh
cd ops/ansible
.venv/bin/ansible-playbook -i inventory.local.yml --limit YOUR_HOST host-hardening.yml
```

It first proves a fresh key-only login from the controller, installs
`/etc/ssh/sshd_config.d/00-simplestchat-hardening.conf` (`PasswordAuthentication no`,
`KbdInteractiveAuthentication no`, `PubkeyAuthentication yes`,
`AuthenticationMethods publickey`, `MaxAuthTries 3`, `LoginGraceTime 20`,
`AllowAgentForwarding no`, `X11Forwarding no`, `AllowUsers` limited to the inventory's
operator account, and `PermitRootLogin no`, or `prohibit-password` when the inventory
itself connects as root), checks the daemon's effective settings with `sshd -T` before
reloading it, proves the key login again afterwards, and turns off LLMNR and multicast
DNS through a `systemd-resolved` drop-in. Existing sessions stay connected. Keep a
second key or console access available before running it; a password is no longer a
way in, and another operator account needs `schost_allow_users` in inventory first.

Host package updates remain explicit: `site.yml` accepts one-run
`-e scbench_upgrade_packages=true -e scbench_reboot=true` only after its public
service and workload preconditions pass. Do not leave these flags enabled in
inventory. An unattended package transaction can restart dependencies outside
the release lock, so this project does not enable unattended installation or
reboots. The operator should review security advisories daily, apply exploitable
critical fixes within 48 hours and other security fixes within seven days, and
record the reviewed package/image versions and maintenance evidence. These are
operating targets, not an enforced patch SLA or a claim that pinned packages
remain vulnerability-free. The image/runtime version pins need deliberate updates.

The host's Debian package repositories are signed but not snapshot-pinned;
`state: present` host prerequisites and explicitly requested upgrades can change
between provisioning dates. Container digests and source revisions pin selected
inputs, not a bit-for-bit rebuild of every operating-system package.

When IPv6 forwarding is enabled, the managed uplink uses `accept_ra=2` to keep
its provider-supplied default route. This assumes the provider isolates neighbor
router advertisements on that interface. On a shared or untrusted layer-2
network, supply a reviewed static route or enforce router-advertisement filtering
before enabling that behavior.
