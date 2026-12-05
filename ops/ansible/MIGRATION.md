# Move an existing site to a fresh VPS

`simplestchat-release migrate` moves the supported public deployment between two
explicitly selected Debian 13 x86_64 hosts. It preserves the database and
deployment secrets, uses a verified signed release image, and prepares the
destination while the source remains live. The source is stopped only for the
final database archive and cutover. No image is built on either server.

The destination must have no application containers or database files. Existing
prepared configuration is accepted only for the selected destination origin, and
existing secrets must exactly match the source. A different destination database
is never replaced. The command verifies physical machine identities, so two SSH
aliases cannot accidentally select the same machine.

## Prepare the two inventories

Keep the current source inventory and create a separate ignored destination
inventory using the [public configuration guide](PUBLIC.md). Both must explicitly
set `ansible_host`, `ansible_user`, an absolute `ansible_ssh_private_key_file`,
`scpub_enabled: true` and the correct `scpub_domain`. Establish trusted key-based
SSH access first. Non-root users need passwordless sudo. The controller is the
source-built `simplestchat-release` executable; build it and select the pinned
GitHub CLI as [RELEASES.md](RELEASES.md#prepare-the-controller-before-credentials)
describes, before supplying credentials. It also needs the maintained Ansible
environment and curl.

Open the destination's public HTTP/media/TURN ports as described in the public
guide. For a new hostname, point its DNS at the destination before running the
command. To keep the existing hostname, leave DNS on the source until the
controller reports `awaiting_dns_cutover`; use distinct literal IP addresses for
both inventories' `ansible_host`, and explicitly set both destination
`scpub_announce_ip` and `scpub_announce_ipv6` (use `''` when IPv6 is absent).
The controller never edits DNS. To preserve existing
passkeys, the destination hostname must belong to the source's actual WebAuthn RP ID,
normally the existing hostname or one of its subdomains. The controller reads and
retains that identity rather than trusting an inventory guess.

Keep `scbench_upgrade_packages` and `scbench_reboot` false. Set the destination's
network allowance and port speed from the provider's provisioned values:
`scpub_transfer_allowance_tb: 0` means unlimited, and `scpub_port_mbps` is the
advertised port speed, not a bandwidth measurement. VirtIO often reports an
unknown interface speed.

Service opt-ins belong in the destination inventory:

```yaml
scpub_registration_enabled: true
scpub_turn_enabled: true
scpub_backup_enabled: true
scmon_enabled: true
scmon_external_repository: OWNER/REPOSITORY
```

The controller prepares and activates the relay after HTTPS has obtained its
certificate, then enables the selected local backups and monitoring. Offsite
backup destinations and credentials are separately managed by [BACKUPS.md](BACKUPS.md);
they are not silently copied to another machine.
Prometheus time-series files remain on the retained source disk; the destination
starts a new time-series store. Database-backed operational history is migrated.

The relay, backup and monitoring playbooks run the signed Ops executable and
refuse a host without it. The controller delivers that executable to the
destination while it stages the release there, long before the source is
stopped, so the three apply as on any prepared host.

## Run one migration

Run the focused checks relevant to the change, push the clean committed `main`
revision directly, and run this command from that same checkout. The controller
checks that the tools match published `main`, and holds every tracked file under
`ops/ansible` and `build` as an original: do not edit them while a move runs, or
it stops at its next step. The complete local CI gate remains available but is
not required before every push. A move requires that revision's successful
main-push CI run and its signed application and Ops artifacts. Its first step
verifies the application's attestation and authenticates the Ops executable on
the controller, before either host is contacted. Both machines are then
inspected, read-only, by that executable: it is copied into a private directory
under `/var/tmp` (a host's `/run` forbids execution), checked against its signed
digest, run uninstalled and removed again. Preparation then leaves the same
bytes beside the move's request on both machines, as
`/srv/simplestchat-public/migrations/<operation-id>/simplestchat-ops`, and every
later step of the move runs them only after joining them against that digest
again: freezing, restoring, verifying, sealing, recovering and retiring, and the
certificate handoff of a kept hostname. A source keeps the release it has
installed. Staging verifies the same application originals once more and
installs the executable on the destination.

`--revision FULL_COMMIT` selects an ancestor application release independently
of the migration tools, so moving servers need not also upgrade the application.
That revision needs its own successful main-push run and both signed artifacts.

```sh
/absolute/controller/target/native-maintenance-controller/TARGET/debug/simplestchat-release \
  migrate \
  --repository swiftraccoon/simplestChat \
  --source-inventory /absolute/checkout/ops/ansible/inventory.local.yml \
  --source-origin https://chat.example.com \
  --source-limit public_vps \
  --inventory /absolute/checkout/ops/ansible/inventory.local.next.yml \
  --origin https://next.chat.example.com \
  --limit public_vps \
  --activate-inventory /absolute/checkout/ops/ansible/inventory.local.yml \
  --update-canary
```

Every path is absolute. `--gh` and `--ansible-playbook` select caller-trusted
tools explicitly; `--application-artifact-dir` and `--ops-artifact-zip` supply
[retained artifact inputs](RELEASES.md#optional-retained-artifact-inputs), which
are verified like downloaded ones. `--wait-seconds` bounds the wait for CI
(default 3600). The command prints one JSON report and exits zero only for a
complete move. A wait or a step that outlasts its time ends the move with status
124 and `failureClass: migration_deadline_exceeded`; recovery is the same as
after the step failing.

An unsigned retained release cannot be moved. Every host step of a move is a
command of the signed Ops executable, which exists only for a revision whose
main-push CI succeeded: move a signed revision, or select a signed ancestor
with `--revision` and release the newer commit on the destination afterwards.

`--activate-inventory` optionally replaces the existing ignored source inventory
with the verified destination configuration. Its original bytes are retained
privately and checked again before replacement; concurrent changes cause refusal.
The destination alias, service opt-ins, exact revision and preserved RP ID remain
in the active inventory. `--update-canary` optionally changes GitHub's existing
`CANARY_ORIGIN` from the source origin to the destination after cutover. It leaves
`CANARY_ROOM` unchanged. Both options are off by default, and their individual
outcomes are retained if either final selector update fails.

## Bridge cached DNS after a same-hostname move

If resolvers still return the old address after the destination is healthy and
the source is sealed, an explicitly requested temporary handoff can forward HTTP
and HTTPS to the destination. Use the retained **source** inventory, not the
activated destination inventory, and the move's retained variables, which name
the operation and the digest of the executable the move keeps on the source:

```sh
ANSIBLE_CONFIG=ops/ansible/ansible.cfg ops/ansible/.venv/bin/ansible-playbook \
  -i ops/ansible/inventory.local.source.yml --limit public_vps \
  ops/ansible/dns-handoff.yml \
  -e @results/migration.ATTEMPT/variables.json \
  -e schandoff_source_ip=OLD_PUBLIC_IPV4 \
  -e schandoff_target_ip=NEW_PUBLIC_IPV4 \
  -e schandoff_domain=chat.example.com \
  -e schandoff_ttl_seconds=7200
```

The playbook joins the bytes of that executable again and runs its `migrate
handoff` step, which requires the original app, proxy and database to remain
stopped with restart disabled. A separate read-only Caddy container uses a private snapshot of
the existing hostname certificate, preserves the upstream Host and TLS SNI, and
verifies the destination's certificate. It binds only the old IPv4 TCP ports 80
and 443; media uses the destination addresses announced by the application.
A systemd timer stops only that exact container ID after two hours. The original
application and database remain sealed. Private command logs, certificate copies
and `ownership.json` stay under the source transaction's `dns-handoff/` directory;
the playbook refuses to overwrite an existing handoff attempt.

## Keep the existing hostname

Lower the A/AAAA records' TTL before the migration and allow the previous TTL
to expire. Keep their addresses on the source during preparation. The controller
copies the existing valid hostname certificate, private key and issuer metadata
into protected destination storage, then verifies HTTPS and TURN using the
destination IP with the original hostname and certificate validation intact.
Existing differing destination certificate files are refused.

Pass the same HTTPS URL as `--source-origin` and `--origin`. The controller
preserves the owner email, WebAuthn RP ID and complete database unchanged. After
restoration, it durably seals the old server, disables its managed timers and
container restart policies, and stops its database before the destination starts.
Once destination checks pass, it prints `awaiting_dns_cutover` with the required
addresses. Change the A record and any AAAA record to those addresses. An old
AAAA record also prevents completion. `--dns-wait-seconds` bounds the wait
(default 600, maximum 1800); zero performs one bounded observation.

The controller checks both DNS address families and performs ordinary public
HTTPS verification before activating the destination inventory. The controller
requires `dig` for this mode. The old server stays stopped while cached DNS
records expire; existing calls disconnect at cutover. No canary-origin change is
needed when the hostname stays the same.

If the DNS wait expires, the destination remains the writable deployment and
the source remains sealed. Inspect the retained evidence, finish the DNS change
and verify the destination before updating the active inventory; never rerun the
data transfer or restart the old database to handle a DNS delay.

The migration preserves all database tables, including accounts, passkey
credentials, rooms, roles, invitations and private operational history. It compares
deterministic complete-row hashes and counts, sequences, migration checksums,
schema definitions, ownership and privileges before starting the destination.
The source and destination must use the same pinned PostgreSQL image and server
version. The bounded archive limit is 512 MiB; oversized or unsupported contents
fail before restoration rather than being skipped.

When the hostname changes, the managed owner email changes from `owner@<source-domain>` to
`owner@<destination-domain>` in one destination-only transaction. Every other
owner field, including UUID, password hash and authentication version, must remain
identical. Other accounts retain their existing email addresses. Users sign in
again because browser session cookies belong to the original hostname. When the
hostname stays the same, existing session cookies retain their origin. Live calls
and chat history held only in application memory cannot migrate; they are not
stored in the database archive.

Verification makes bounded anonymous HTTPS GETs of the health, readiness, home
page, capabilities and `/app-version.json`, whose revision must be the moved one;
it retries inside one 90-second window while the certificate is issued and does
not send chat or create accounts. The configured media canary remains the
separate direct-media and TURN check after switching `CANARY_ORIGIN`.

## Failure and recovery

Each invocation has private controller evidence under `results/migration.*` and
root-private host evidence under
`/srv/simplestchat-public/migrations/<operation-id>/`. These include the request,
the frozen inventories every play used, each play's exact variables
(`play-NN.json`), original inventory bytes when requested, the verified
application's identity, the authenticated Ops executable (`ops/`) and its
identity, every command's output, database archive hashes, logical
snapshots and a phase receipt (`phase-NN.json`) written before each host
operation. Database values, archive contents and credentials must remain private.
Once both hosts are frozen in those private inventories, editing your own
inventory files no longer affects the move.

A failure before destination startup attempts to confirm its app and proxy are
stopped, then restore the recorded source services. The freeze step itself also
attempts this recovery if archive creation fails. A disconnected controller can leave its
bounded remote freeze unit running; the workload lock then refuses concurrent
recovery until that unit settles. The outcome explicitly reports manual recovery
when automatic recovery cannot finish. Recovery is never allowed after the source's
durable cutover seal: the destination may already have accepted writes even if
the controller lost its connection. At that point repair the destination using
the retained evidence; restarting the old source would create two divergent sites.

An interrupted controller (Ctrl-C or a termination signal) starts nothing more,
including the two recovery plays. If its `outcome.json` then reports
`recovery: manual_recovery_required` with `sourceFreezeAttempted: true` and
`destinationStartupAttempted: false`, wait for the remote freeze unit to settle
and run the same two plays from the retained evidence, in this order, and the
second only after the first succeeded:

```sh
cd /absolute/checkout
for action in stop-target resume-source; do
  ANSIBLE_CONFIG=ops/ansible/ansible.cfg ops/ansible/.venv/bin/ansible-playbook \
    -i results/migration.ATTEMPT/migration-inventory.json \
    --limit migration_source:migration_target ops/ansible/migration-data.yml \
    -e @results/migration.ATTEMPT/variables.json -e scmig_action="$action" || break
done
```

Successful retirement stops the old application, database and relay, disables
their managed timers and container restarts, and retains all old volumes and
archives. The VPS itself is not deleted. An incomplete attempt is not replayed
automatically: inspect `outcome.json`, `variables.json`, the phase receipts and
both host journals before any explicit recovery action. Never remove a journal
to bypass an unfinished operation.

If restoration failed before the destination app or proxy was ever created and
source recovery succeeded, the explicit step
`/srv/simplestchat-public/migrations/<operation-id>/simplestchat-ops migrate
abort-target --request
/srv/simplestchat-public/migrations/<operation-id>/request.json`, run as root on
the destination, retains the failed PostgreSQL directory inside that attempt as
`retained-postgres`.
It checks the unfinished destination journal, unchanged configuration and owned
database mount, stops and removes only that PostgreSQL container, then finalizes
the aborted attempt. If the shared journal advances but the attempt journal write
is interrupted, rerun the same command. It rechecks the request and host
state and completes the interrupted phase. A published final phase also
requires the retained database and its empty replacement to exist. It never deletes database files or accepts a completed
restore or any existing app/proxy container. After inspecting that result, run a
new migration to take a fresh source archive; do not reuse the failed archive.

CI replays recorded moves, refusals and recoveries through the controller's
production transaction with scripted tools, evaluates the playbooks' selection
guards with Ansible itself, replays every recorded invocation of the earlier
host helper against the executable's own steps, and runs the snapshot against a
disposable PostgreSQL: a real dump and restore that exercises row preservation,
partitioned storage, schema and grant drift and the owner's rename. No hosted job
moves a real deployment between two hosts.
