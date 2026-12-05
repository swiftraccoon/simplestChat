# Automated private VPS capacity measurements

`simplestchat-release vps-capacity` prepares an exact source revision, builds
its images, runs a bounded capacity experiment and collects the evidence on the
controller. It uses the existing Ansible playbook, the image-build service and
the `load_test capacity run` measurement engine, through an explicitly selected
signed Ops artifact, whose executable a new run installs on the host through the
production delivery tasks. Preparation and image building are explicit options;
each measurement creates a new run.

The controller owns preparation, SSH transport, systemd execution, collection,
recovery and local evidence extraction; Ansible still provisions the host. The
standalone host binary targets Debian 13/x86_64 with systemd. Fedora runtime
images remain separate measured workload inputs and do not establish the host
executable's ABI compatibility.

The request parser distinguishes integers from floats, requires finite quotas
and refuses unknown fields. Requests are bounded at 512 KiB and report/inspection
inputs at 8 MiB, using the capacity tool's JSON numeric-token adapter and Serde's
bounded nesting and Unicode-scalar domain. Unpaired surrogates and deeper JSON are
refused. Calibration reports use schema version 2 and represent undefined cost
ratios as JSON null. JSON numbers must be finite. Container image identities must be strings. Unit output is bounded at 16 MiB, matching the two captured
streams. The operation owner must also bound aggregate snapshot count and bytes;
per-record limits alone do not establish an aggregate collection budget.
Argument generation returns only the `run` suffix, so an operation owner
must select and verify the actual executable. A residual snapshot is evidence of
ownership; destructive recovery must still re-inspect each immutable ID at the
last operation boundary.

Use a dedicated private benchmark host prepared with the
[bootstrap controller](BOOTSTRAP.md), the pinned Ansible Python environment,
and a clean committed checkout. The full `--revision` must equal the controller
checkout's `HEAD`. The remote checkout must also be clean at that revision.
For later collection or recovery, use a clean checkout of the run's original
revision so the controller, host protocol and retained evidence agree.

The inventory must be a caller-owned, mode `0600` static YAML or JSON file
with exactly one `benchmark_hosts.hosts` entry, a private SSH key and trusted
host keys. `--limit` selects that exact inventory alias. Executable inventories,
plugins, YAML aliases/tags/duplicate keys, templates, group variables and
unsupported host fields are refused without invoking Ansible. The
[bootstrap inventory contract](BOOTSTRAP.md#rerun-and-advance-the-source-revision)
lists the accepted fields. Preparation uses one private validated JSON snapshot,
so later changes to the operator's inventory cannot redirect the operation.
The controller uses
direct SSH with strict host-key checking and noninteractive sudo; password-based
first access belongs to bootstrap. Private keys, inventory and generated
evidence remain outside tracked source. The controller refuses a public host,
running containers, active builds or tests, and unfinished cleanup records.

## Controller and authenticated host operation

Build the controller before supplying its GitHub credential. Select the signed
Ops artifact from the successful CI attempt for this exact committed revision;
the run, attempt and artifact IDs are mandatory. The artifact's authenticated
selection is retained through transport, collection and final replay. No Ops
candidate executes on the controller.

```sh
cargo build --locked -p simplestchat-release --bin simplestchat-release
target/debug/simplestchat-release vps-capacity \
  --inventory ops/ansible/inventory.local.test.yml --limit test_vps \
  --revision "$(git rev-parse HEAD)" \
  --ops-ci-run "$OPS_CI_RUN_ID" --ops-run-attempt "$OPS_RUN_ATTEMPT" \
  --ops-artifact "$OPS_ARTIFACT_ID" \
  --label audio30-one-worker --audio-only --runtime-seconds 900 \
  --server-cpus 1 --generator-cpus 4.8 --app-cpus 5
```

The controller requires `GH_TOKEN` for authenticated acquisition. Of its children
only the three of a new run's install step receive it: the `gh` listing of the CI
run's artifacts, the application verifier and the delivery playbook, whose
production tasks export the signed Ops pair with it. SSH, Git, provisioning and
workload children never receive it. The example
presumes an already prepared host and images; add `--prepare` and
`--build-images` explicitly when needed; `--help` lists every workload flag with
its default. Running an experiment still requires selecting the target, quotas
and duration; source tests are not a capacity measurement.

A new run installs the selected artifact on the host exactly as a release
delivers Ops to a prepared host. `ops/ansible/capacity-ops-install.yml` binds the
play to the one inventory host the controller selected, creates the release roots
a prepared host holds before its first release (`/usr/local/libexec/simplestchat-public`
at 0755, `/etc/simplestchat-public` and `/srv/simplestchat-public` at 0700) and
imports the production `tasks/signed-ops.yml` unchanged: on the controller it
exports the signed pair, and on the host it checks the copied archive and the
candidate against the export's digests and runs `distribution install` or
`upgrade`. A final assertion requires
`/usr/local/libexec/simplestchat-public/simplestchat-ops` to be a root-owned
regular file with mode 0755 and one link, with the size and SHA-256 the controller
authenticated. The benchmark host keeps that installed executable, like any
prepared host, and each delivery leaves its private copy under
`/usr/local/libexec/simplestchat-ops-bootstrap/<nonce>/`, as a release does.

The production tasks join the Ops selection to the signed application artifact of
the same CI run and attempt, so a new run downloads two artifacts. The Ops artifact
is downloaded twice: once for the controller's own authentication and pins, once
by the tasks' export. The CI run's production artifact
`simplestchat-production-<revision>`, its image archive included, is downloaded and
authenticated by `simplestchat-release verify`, as `release.yml` runs it, only to
supply that join; the measured images are still built on the host from the prepared
source.

Every request runs the installed executable,
`[sudo -n --] /usr/bin/env -i PATH=/usr/sbin:/usr/bin:/sbin:/bin LC_ALL=C HOME=/root
/usr/local/libexec/simplestchat-public/simplestchat-ops capacity-vps serve
--transport-json HEADER`, with only the framed request on stdin. `serve` takes its
first monotonic sample as the origin of every deadline; SSH, sudo and exec before it
are bounded by the controller's dispatch deadline. It requires the installed file to
be the root-owned, single-link mode 0755 executable the header pins
(`ops_capacity_installed` otherwise), and its own running image, opened through
`/proc/self/exe`, to be that inode with the same bytes (`ops_capacity_identity`);
this requires trusted Linux procfs. The installed directory, the file and the running
image must stay unchanged until the response. The systemd worker runs the same
installed path under the same checks.

Preparation retains one SSH lease while Ansible runs. EOF on either lease stream,
extra stdout after the ready record, interruption or a failed custody check
cancels preparation. Ansible and its streams finish before the controller sends
the exact release line and closes stdin. All phase budgets derive from the
original invocation.

Use `--collect RUN` or `--recover RUN` with the original revision and artifact
selectors to adopt a saved run's original workload. Neither mode starts another
workload or installs anything: the installer refuses while a worker holds the
workload lock and after an unfinished journal, the states collection waits
through and recovery resolves. Both use the installed executable, which must be
the one the run's retained selection names; otherwise the host refuses with
`ops_capacity_installed` and the controller stops with its fixed message, "The Ops
executable installed on the private VPS is not the one this run's selected artifact
names". A later new run that selects another artifact replaces the executable an
uncollected earlier run needs (the installer refuses only while that run's worker
still holds the lock); a new run with the earlier selectors installs it again before
its preflight refuses the busy host, after which the earlier run can be collected.
A lost start acknowledgement remains uncertain and is never retried
automatically. Recovery rechecks immutable container ownership immediately before
stopping or removing it; cleanup cannot convert a failed measurement into a pass.

Control responses are closed finite JSON. Saved private workload/outcome bytes
retain the existing numeric policy through string envelopes, with an 8 MiB
whole-response ceiling. Archives are bounded at 512 MiB compressed, 1 GiB
expanded, 144 MiB per member and 10,000 logical files. Extraction retains the
shared nofollow namespace limits: each derived absolute directory path is at most
4,096 bytes and 32 components, with no ASCII controls. Those limits include the
controller evidence ancestry. Sparse PAX metadata is refused because the selected
tar reader cannot reproduce that extension's extraction semantics. Canonical host
evidence contains shallow regular files.

The generated execution inventory explicitly replaces `scbench_revision` with
the selected revision. Original operator bytes remain retained and checked. YAML
scalar behavior, omitted/null distinctions and private numeric evidence keep the
documented reference domain; ignored revision scalars are the deliberate inventory
difference. The pinned Ansible runtime remains trusted.

## Measure thirty active microphones per room

This example describes a six-vCPU test host with a quoted 2 Gbit/s port and
$12.32 monthly price. Replace the inventory and alias with your own private
benchmark host. Port speed and price are planning inputs, not measurements.

```sh
target/debug/simplestchat-release vps-capacity \
  --inventory ops/ansible/inventory.local.test.yml --limit test_vps \
  --revision "$(git rev-parse HEAD)" \
  --ops-ci-run "$OPS_CI_RUN_ID" --ops-run-attempt "$OPS_RUN_ATTEMPT" \
  --ops-artifact "$OPS_ARTIFACT_ID" \
  --prepare --build-images --label audio30-one-worker \
  --workload meetings --first-size 30 --steps 1 --meeting-size 30 \
  --speakers 30 --audio-only --chat-interval-ms 30000 \
  --server-cpus 1 --generator-cpus 4.8 --app-cpus 5 \
  --port-mbps 2000 --monthly-price 12.32 --runtime-seconds 900
```

The server has one CPU and one media worker; the generator has a separate
4.8-CPU quota. `--app-cpus 5` describes the intended deployment for projection,
while `--server-cpus` controls the measured server. These are separate budgets:
a projection to five app CPUs does not mean five CPUs were tested.

Every participant publishes continuous synthetic browser-profile audio and
receives all twenty-nine peers. The current speech profile uses 32 kbit/s RTP
payloads at fifty packets per second. Text uses the same signaling connections:
each participant sends a 128-byte public message approximately every thirty
seconds, staggered across the room. New text sends stop two seconds before the
measurement ends so acknowledgements and peer delivery can complete. This is a
specific speech and text workload; cameras and higher-bitrate music need their
own measurements.

Normal runs have a thirty-second warmup and a sixty-second measurement window,
in addition to their population-dependent join ramp. The server's participant
and broadcaster room limits both equal `--meeting-size` for meeting workloads.
A full thirty-person room therefore exercises the configured limit.

`--steps 1` tests only the chosen population. A pass establishes a lower bound;
it does not find the maximum. Repeat a population to observe variation, then
increase it in whole-room increments. For example, sixty participants with
`--meeting-size 30 --server-cpus 2 --generator-cpus 3.8` exercises two rooms and
two workers on the same six-vCPU host. A room's publishers stay on its primary
worker; receive-side routers can use other workers as the room grows. Additional
workers therefore need direct measurement rather than an assumption of linear
scaling within a room.

For an adaptive search, increase `--steps` and allow enough elapsed time for
all join ramps, warmups and measured intervals. The existing search rules and
resource limits remain authoritative; see [sizing a host](../../docs/performance.md#sizing-a-host).
Generator throttling invalidates a measurement and must not be reported as a
server limit. Repeat useful boundaries before making a hosting recommendation.

## Preparation, image identity and repeated runs

`--prepare` runs `site.yml --tags source,benchmark` with the exact revision and
both OS-maintenance flags set to `false`. It holds the canonical workload lock
through preparation. The controller supplies the selected SSH trust settings
as one-run overrides, preserving the stored inventory. Initial OS maintenance
belongs to bootstrap's explicit `--initial-maintenance` option.
The controller continuously checks the SSH lease while Ansible runs. Lease loss,
excess output or a deadline terminates and reaps the owned command group; an
interrupted preparation remains a failure that requires inspection before retry.

`--build-images` starts the canonical image-build service and observes its
result. Successful builds retain immutable local image identities in
`artifacts/<revision>/images.json`; the controller verifies both revision labels
and the nonroot runtime user before testing. The image-build service reuses an
already verified manifest. Failed builds retain their attempt logs on the host
under the same revision's artifact directory.

After a successful preparation/build, omit `--prepare --build-images` to repeat
measurements against those exact images. All other workload flags remain
explicit. No failed measurement is automatically restarted, and no earlier
evidence directory is overwritten. A new code revision needs its own prepared
checkout and verified images.

The measured server uses `--network none`; the generator shares its isolated
network namespace. There are no host port mappings, bridge, default route or
external network access. Bounded control requests run inside the server over
loopback using the image's Bash TCP support. Both containers use UID/GID
`10001:10001`, a read-only root, dropped capabilities, `no-new-privileges`, disabled
core dumps, CPU/PID/memory limits and an equal memory/swap ceiling. Docker logs
rotate at three 10 MiB files; Podman uses a size-bounded `k8s-file` log. The
generator writes to an anonymous `/results` volume, removed with its owning
container during normal cleanup and explicit recovery. This writable volume is
not a disk quota; keep the documented free-space reserve on the dedicated host.
These guest-room tests use
neither PostgreSQL nor a public TLS/TURN path. They measure synthetic forwarding
and signaling on the host, rather than browser speech decoding or Internet
delivery. In particular, `--port-mbps 2000` does not verify a provider's 2 Gbit/s
network claim. Shared-vCPU contention can also change between measurements.

## Bounds and verdicts

The remote workload runs in a named transient systemd service under the same
exclusive lock as the canonical benchmark and image builder. It is disabled
from restarting. `--runtime-seconds` bounds total worker time, including setup
and join ramps; the accepted range is 120–21,600 seconds, default 7,200. Systemd
allows a bounded cleanup interval after termination. A controller disconnect
does not remove that remote deadline.

Successful services retain their completed state until collection. The controller
recognizes `active/exited` with no main process as finished, records its result,
then stops that exact completed unit. Later collection uses the retained result
after systemd unloads the unit. An uncollected completed service still blocks a
new run, so collect its evidence before starting another experiment.

`--quick` shortens the measurement to thirty seconds. It cannot be combined
with a thirty-second chat interval, which also needs a two-second delivery
drain. Invalid combinations are rejected before a workload starts. Other input
bounds, the per-room text rate limit, and retained-evidence limits are enforced
by the controller and generator.

The controller returns zero only when every requested step is valid and passes,
the worker exits successfully, and final container inspection confirms cleanup:
after the archive, the host concludes the run only when its unit is terminal with
an empty cgroup, its journal is finalized, a fresh inspection finds no container
beyond the run's baseline and its outcome or recovery receipt proves cleanup.
Missing reports, invalid generator observations, workload failures, timeouts and
uncertain cleanup return nonzero. An adaptive search may retain useful passing
lower bounds before a failing step; its nonzero result preserves that distinction.

Subprocess stdout/stderr are drained concurrently and limited before bytes reach
disk or a memory buffer. General controller commands have 2 MiB per-stream limits;
remote JSON responses and worker logs have 8 MiB limits per stream. Archive
downloads have a separate 512 MiB ceiling. A limit failure stops the owned process
group, retains bounded evidence and cannot become a passing measurement. Docker
log reads request only the last 1,000 lines and retain at most 200,000 characters.

Audio coverage requires at least 95% of the expected packet count for every
continuous audio consumer, alongside the existing connection, sustained-media,
CPU, memory and datagram-drop checks. Text requires matching acknowledgements
and exactly one correct delivery to every intended peer within two seconds.
Inspect the observed ratios and latency distributions; these minimum coverage
gates alone are not a claim of decoded audio quality. The
[load-generator guide](../../load_tests/README.md) defines the detailed checks.

## Collected evidence

Each invocation creates `results/vps-capacity.<UTC-time>.<random>/` locally.
Its private `report.json` records the selected revision, run ID, original
workload settings, lifecycle status and verdict. Preparation logs, SSH operation
responses and failures remain alongside it. Successful collection also retains
`remote.tar.gz`, its SHA256 identity and an extracted `remote/` directory.
Archives accept only bounded regular files with safe relative paths; links,
special files, duplicate destinations and oversized contents are rejected.

Remote evidence lives under
`/srv/simplestchat-bench/results/capacity-controller.<run-id>/`. It includes:

- The request, command arguments, image identities and service invocation.
- `workload/calibration.json`, per-step reports, load-generator results and logs.
- The container ownership journal and before/after container identities.
- Worker outcome, final systemd result, bounded service logs and collection status.
- A separate recovery receipt if recovery was explicitly requested.

Within each workload step, untrusted generator JSON lives in `generator/`.
Host-generated `generator.log`, `server.log`, `step.json`, metrics and
`collection.json` remain outside it. Collection streams an uncompressed results
archive with a 144 MiB transfer ceiling, validates the entire member list before
extraction, and opens only new regular files with `O_EXCL` and `O_NOFOLLOW`.
Only `load_test_summary.json` (8 MiB) and `load_test_results.json` (128 MiB) may
complete a measurement. A timeout marker, missing file, failed transfer,
duplicate name, link, special file, traversal or oversized file invalidates it.
Physical tar headers and extended metadata are bounded before general parsing.
The host-generated collection manifest records the exact size and SHA-256 of
each accepted file and the transferred archive. After successful publication,
the redundant raw archive is removed; failed transfers retain bounded evidence.
JSON reads independently refuse links and nonregular files. Download expansion
counts all decompressed bytes, including metadata and padding, toward its 1 GiB
limit, and rejects trailing or concatenated compressed streams.

Diagnostic container inspections retain only identity and lifecycle fields.
They exclude container environment variables and scoped metrics credentials.
An interrupted run may lack a calibration or generator summary; its lifecycle
evidence still explains why it cannot count as a passing measurement.

## Collect or recover an interrupted run

Use the run ID from the controller's local `report.json`, with the same target
and original source revision. Collection waits for the existing unit to finish,
then retrieves its results without starting another measurement:

```sh
target/debug/simplestchat-release vps-capacity \
  --inventory ops/ansible/inventory.local.test.yml --limit test_vps \
  --revision ORIGINAL_FULL_COMMIT \
  --ops-ci-run "$OPS_CI_RUN_ID" --ops-run-attempt "$OPS_RUN_ATTEMPT" \
  --ops-artifact "$OPS_ARTIFACT_ID" \
  --collect ORIGINAL_32_CHARACTER_RUN_ID
```

When the unit has stopped but verified owned containers remain, use `--recover`
instead of `--collect`. Recovery verifies each exact container ID, run label,
expected name and requested image again before stopping and removing it.
Generators are removed before servers because they share the server's network
namespace. Unknown or mismatched resources are preserved, and an uncertain
ownership record continues to block another run.

Recovery does not restart the workload or convert a failed measurement into a
pass. Its receipt separately records cleanup; the original failure remains
available. Both commands create new local evidence directories. Do not combine
them with `--prepare` or `--build-images`, and do not delete journals or locks to
bypass a refusal. Host failure and reboot can erase `/run` state; retain the
durable evidence and inspect ownership before performing another experiment.

## Verify the controller and worker offline

The controller, host worker and measurement engine have their own suites. They
test invalid archive metadata, output overflow, changed inventory or source and
lease loss with isolated fixtures, and start no container or remote command:

```sh
cargo test --locked -p simplestchat-release capacity_vps -- --test-threads=1
cargo test --locked -p simplestchat-ops capacity_vps -- --test-threads=1
cargo test --locked -p simplestchat-load-test capacity
```

They establish neither capacity nor image provenance; only a measurement on the
host does.
