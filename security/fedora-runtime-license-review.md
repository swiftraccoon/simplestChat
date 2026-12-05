# Canonical runtime RPM license context review

## Vim removal from the runtime image, 2026-12-04

The pinned Fedora 44 base contains `vim-minimal` and `vim-data` at
`2:9.2.967-1.fc44`. Its first layer remains part of the published image.
The runtime build copies its 5,021-byte Vim software notice to
`/usr/share/licenses/simplestchat/fedora-base-vim/LICENSE`, removes both packages
before upgrading Fedora, and checks both package absences and the notice SHA-256.
The notice digest is `0b3f1f330cb1b179bb17c7c687d4cec601e0aa3462bc7f890ad4c3888d37d720`.
The copied file is unowned by an installed RPM. The Docker build verifies it
separately from the installed-package notice collector.

The prior image contained `2:9.2.1302-3.fc44`. Both RPMs carried the same
source-wide declaration as the preceding Fedora build. Fedora's source RPM
and the tagged Vim sources contain the same software license and manual as
the preceding review. The image and Fedora RPM both supplied that exact software
notice. The server and operations playbooks require neither editor package.
On the pinned amd64 base, DNF removed exactly those two packages and its
dependency check passed. The removal retires their two active
`9.2.1302-2.fc44` license exceptions. Earlier signed images retain their own
signed security verdict and evidence. [Failed image scan](https://github.com/swiftraccoon/simplestChat/actions/runs/47478882166/job/145544806128)
and [Fedora's 9.2.1302-3 build](https://koji.fedoraproject.org/koji/buildinfo?buildID=3147223).

## vim 9.2.1302-2 refresh — 2026-11-11

The canonical packages `vim-data` (noarch) and `vim-minimal` (x86_64) changed from
`2:9.2.1202-1.fc44` to `2:9.2.1302-2.fc44` when the runtime package layer was
rebuilt from the Fedora 44 repositories (the layer cache was lost), observed in
[CI run 42952247902](https://github.com/swiftraccoon/simplestChat/actions/runs/42952247902)
at revision `fabe1e1c`. Their **exact 9.2.1302-2 PURLs replace the 9.2.1202-1
scopes** in the active ledger. The 26 other image-license assessments that image
matched remain unchanged. The
[new evidence](license-evidence/fedora-vim-2026-11-11.json) records this separate
source review; the 2026-10-19 evidence remains byte-for-byte historical. Owner
`swiftraccoon` and expiry **2026-11-29** remain unchanged.

Both packages retain the complete declaration `(Vim AND LGPL-2.1-or-later AND MIT
AND GPL-1.0-only AND (GPL-2.0-only OR Vim) AND Apache-2.0 AND BSD-2-Clause AND
BSD-3-Clause AND GPL-2.0-or-later AND GPL-3.0-or-later AND OPUBL-1.0 AND
Apache-2.0 WITH Swift-exception)` and fingerprint
`license:d40108afa2b4493cd6b9aa96c8d5709f0e5c0209d1548bbb5817c869d7c654b0`. Only
the Syft declaration's provenance layer digest changes. No term is removed from
the declaration and no license is added to the global allowlist; the Open
Publication context is unchanged and remains limited to documentation without
section VI options.

### Exact source and notice comparison

The official read-only Koji `getBuild` response identifies successful
[build 3137638](https://koji.fedoraproject.org/koji/buildinfo?buildID=3137638),
`vim-9.2.1302-2.fc44`, completed 2026-11-09, and Fedora dist-git commit
`0a69bfb3b5ccea267428da76a91144f639f50951`; Bodhi update `FEDORA-2026-97b00a408b`
reached stable on 2026-11-11. The
[immutable spec](https://src.fedoraproject.org/rpms/vim/raw/0a69bfb3b5ccea267428da76a91144f639f50951/f/vim.spec)
differs from the reviewed 9.2.1202 spec (commit
`b432bbc9eb0a935c8e486646632e7940c1c054a9`, bound by Koji build 3122379) outside
`%changelog` only in the patch level (1202 to 1302), the release (1 to 2) and
the gtk4 build conditional: the three lines that enabled gtk4 from Fedora 45
are replaced by a fixed `%bcond gtk4 0` with a two-line comment, so Fedora 44
keeps building every configuration against GTK 3. Its License line, Source
entries, notice installation and subpackages are unchanged. The commit's sources
manifest binds `vim-9.2-1302.tar.bz2` by SHA-512; the archive (16,011,463 bytes)
was downloaded over HTTPS from the Fedora lookaside and matches. Its `LICENSE`
member (5,021 bytes, SHA-256
`0b3f1f330cb1b179bb17c7c687d4cec601e0aa3462bc7f890ad4c3888d37d720`) is
byte-identical to the installed `/usr/share/licenses/vim-data/LICENSE`, which
matches its RPM digest and the 9.2.1202 review, and its `runtime/doc/usr_01.txt`
(7,322 bytes, SHA-256
`2fccea6a8ee57f1d5d422a5a18d45d02962535dcb5717d914a170df9a708e7e6`) is
byte-identical to the reviewed 9.2.1202 manual and to the upstream `v9.2.1302`
tag, so the Open Publication License statement without section VI options is
unchanged. The pinned Fedora legal data `OPUBL-1.0.toml` (commit `cbd8b74c`) was
re-fetched and still lists `vim` among the documentation exceptions. No
downloaded code was executed.

| Package | Context and retained evidence |
| --- | --- |
| vim-data | Same declaration and fingerprint as 9.2.1202; archive LICENSE and manual re-checked by hash against the installed notice, the reviewed notice and the upstream tag. Fedora's documentation-only Open Publication exception still applies; every software term is retained. |
| vim-minimal | Same exact source RPM and aggregate as vim-data; the retained notice is vim-data's software LICENSE. The gtk4 conditional is disabled on Fedora 44 before and after the change, so no new linked component is inferred. The minimal binary is not treated as governed by the documentation license. |

### Artifact binding and limits

The evidence is [artifact 13826507958](https://github.com/swiftraccoon/simplestChat/actions/runs/42952247902/artifacts/13826507958)
of that run (1,818,523 bytes; its SHA-256 matches GitHub's artifact digest). Its
`outcome.json` binds the runtime notice report, runtime proof and SPDX document
by hash, and the independent Syft report agrees on image ID, revision and the
ordered declaration. That retained image check **failed**: its runtime proof and
vulnerability verdict passed, its license verdict blocked exactly these two
changed scopes before the review and none after it, and its secret verdict
blocked eight rpm-database regions that the
[separate secret review](fedora-rpm-secret-review.md) covers. This assessment
does not relabel the retained run as successful or supply a signed
passing-release attestation. Ledger matching remains exact **PURL plus
fingerprint**; source and notice hashes record review evidence, not additional
automatic matching fields.

## gcc 16.2.1-3 and tzdata 2026f-1 refresh — 2026-11-08

The lost layer cache in
[CI run 42453211328](https://github.com/swiftraccoon/simplestChat/actions/runs/42453211328)
(revision `8f00770ef9ea34ce0adb73132d6e597479241fef`, image
`sha256:b4b3dc32e864f92c17f0cb42062d7799c47d28e6556687f2eba4876691ca1af2`) rebuilt
both Fedora package layers from the 2026-11-08 repositories. The image license
check blocked exactly five scopes: `libgcc`, `libgomp`, `libstdc++` and the static
`libstdc++-static` moved from `16.2.1-2.fc44` to `16.2.1-3.fc44` (x86_64), and
`tzdata` moved from `2026e-1.fc44` to `2026f-1.fc44` (noarch). Their **exact new
PURLs replace the five old scopes** in the active ledger. The separate aarch64
`libstdc++-static` 16.2.1-2 review keeps its own evidence and is not extended to
16.2.1-3. The 25 other image-license records remain unchanged. The
[gcc evidence](license-evidence/fedora-gcc-16.2.1-3.fc44.json) and
[tzdata evidence](license-evidence/fedora-tzdata-2026f-1.fc44.json) record this
separate source review; earlier evidence remains byte-for-byte historical.
Owner `swiftraccoon` and expiry **2026-11-29** remain unchanged.

All four GCC packages keep the complete aggregate declaration and fingerprint
`license:bad17455446a307102f26a2bc7d90d0fd8d1b8f8f9d77bf46cdd3b5f0aac5e9c`; tzdata
keeps `LicenseRef-Fedora-Public-Domain AND (GPL-2.0-only WITH ClassPath-exception-2.0)`
and `license:adb0ac3b20b5f933623670fd873e969dbac77eadd946649c0b7683e0c87b6f82`.
Only the Syft declaration's provenance layer digest changes. No term is removed
from any declaration and no license is added to the global allowlist.

### GCC source and notice comparison

The official read-only Koji `getBuild` response identifies successful
[build 3130496](https://koji.fedoraproject.org/koji/buildinfo?buildID=3130496),
`gcc-16.2.1-3.fc44`, completed 2026-10-30, and Fedora dist-git commit
`79e42aa8526f4487e07566b6a06894ec5eb33baf`; Bodhi update `FEDORA-2026-d732fb97a0`
reached stable on 2026-11-01. Koji build 3082913 binds the reviewed 16.2.1-2 to
commit `751f1a1e4dbcefa2345b538165d4b3bad2826c1c`, whose spec is byte-identical to
the one reviewed on 2026-09-30. Outside `%changelog` the
[new spec](https://src.fedoraproject.org/rpms/gcc/raw/79e42aa8526f4487e07566b6a06894ec5eb33baf/f/gcc.spec)
moves the snapshot from GCC revision `95ef1679dd68f27b3d056a497318089d85aa0d55`
(20260819) to `9854b2abd1c53ec5909a0c6fc2a89d27110865e9` (20261029), regroups the
configure options into common, native and cross sets, and adds cross-compiler and
sysroot packaging that is disabled on Fedora 44 (`build_cross 0`,
`build_sysroot 0`). The single source-wide `License:` line, every Source and Patch
entry, the existing `%files` sections and the `%license gcc/COPYING* COPYING.RUNTIME`
installation are unchanged, and no subpackage overrides the license. Only the GCC
snapshot archive changes in the sources manifest; isl, newlib and nvptx-tools are
unchanged.

At the new revision `libgcc/libgcc2.c`, `libgomp/libgomp.h`,
`libstdc++-v3/include/bits/stl_algobase.h` and `COPYING.RUNTIME` are byte-identical
to the members the 2026-09-30 review hashed (GPL-3.0-or-later with the GCC Runtime
Library Exception 3.1), and `gcc/COPYING`, `COPYING.LIB`, `COPYING3` and
`COPYING3.LIB` are byte-identical at both revisions. The five installed
`/usr/share/licenses/libgcc/` notices match those members, their RPM digests and
the historical notice set. The authenticated canonical native receipt names
`libstdc++-static 0:16.2.1-3.fc44.x86_64` with the same complete aggregate, and
the compiler reports `16.2.1 20261029 (Red Hat 16.2.1-3)`. The new GCC snapshot
archive itself was not downloaded; its manifest SHA-512 is recorded.

| Package | Context and retained evidence |
| --- | --- |
| libgcc | Same declaration and fingerprint; owns the five shared GCC notices, byte-identical to 16.2.1-2 and to the new revision's members. Runtime exception and redistribution conditions are not discharged by this review. |
| libgomp, libstdc++ | Same source RPM, aggregate and fingerprint; no own notice file, so the same-source libgcc notice set remains required. `libgomp.h` and `stl_algobase.h` are unchanged at the new revision. |
| libstdc++-static (x86_64) | Static build input observed in the native receipt, not a runtime file. Same aggregate; member survival through final linking is not asserted. The aarch64 16.2.1-2 record is a separate review. |

### tzdata source and notice comparison

Koji [build 3134735](https://koji.fedoraproject.org/koji/buildinfo?buildID=3134735),
`tzdata-2026f-1.fc44`, completed 2026-11-04, comes from Fedora commit
`940adc24a59d1b113ba27fc67945a56e6d6e4e09`; Bodhi update `FEDORA-2026-eb1954eea8`
reached stable on 2026-11-06. The
[new spec](https://src.fedoraproject.org/rpms/tzdata/raw/940adc24a59d1b113ba27fc67945a56e6d6e4e09/f/tzdata.spec)
differs from the reviewed 2026e-1 spec (commit
`64d594762ddecc2a65d9d5b7ee635a396f0dcf26`) outside `%changelog` only in its
Version and release-version defines and one new patch,
`0001-Revert-zonenow.tab-to-2026a-mostly.patch`, which changes only `zonenow.tab`.
Its License line, Source entries, notice installation and subpackages are
unchanged. The `tzdata2026f.tar.gz` and `tzcode2026f.tar.gz` archives downloaded
over HTTPS from IANA match the commit's SHA-512 manifest; the javazic entry is
identical to the reviewed manifest. The 252-byte `LICENSE` member of both archives
(SHA-256 `0613408568889f5739e5ae252b722a2659c02002839ad970a63dc5e9174b27cf`) is
byte-identical to the installed `/usr/share/licenses/tzdata/LICENSE`, its RPM
digest and the 2026e-1 review. `tzdata-java` and Java payload paths remain absent
from the runtime inventory. No downloaded code was executed.

### Artifact binding and limits

The evidence is
[artifact 13606583207](https://github.com/swiftraccoon/simplestChat/actions/runs/42453211328/artifacts/13606583207)
of that run (1,816,845 bytes; its SHA-256 matches GitHub's artifact digest, and all
21 members equal the reviewed copies). Its `outcome.json` binds the runtime notice
report, runtime proof, native receipt and SPDX document by hash, and the
independent Syft report agrees on image ID, revision and the ordered declarations.
That retained image check **failed**: vulnerabilities passed, the license verdict
blocked exactly these five scopes, and the secret verdict blocked eight layer-001
regions that the [separate secret review](fedora-rpm-secret-review.md) covers.
Replaying the tier's own `license_verdict` over the retained SBOM with the updated
ledger blocks nothing and waives 28 records; that offline replay is not a rerun
of the image gate, and this assessment does not relabel the retained run as
successful. Any image-relevant ledger change also invalidates the cached runtime
package layer, so the next hosted run resolves the Fedora repositories again and
must itself pass. Ledger matching remains exact **PURL plus fingerprint**; source
and notice hashes record review evidence, not additional automatic matching fields.

## util-linux-core 2.41.6 source/RPM assessment — 2026-10-29

The exact `util-linux-core-2.41.6-1.fc44.x86_64` binary RPM and matching source
RPM support the same license context as the retained 2.41.5 assessment. The
[new evidence](license-evidence/fedora-util-linux-2.41.6-1.fc44.json) records
this separate source/RPM review. The new ledger entry is a prospective exact
scanner match for
`pkg:rpm/fedora/util-linux-core@2.41.6-1.fc44?arch=x86_64&distro=fedora-44&upstream=util-linux-2.41.6-1.fc44.src.rpm`;
it is supported by the inspected RPM identity, rather than a new canonical image
observation. Owner `swiftraccoon` and expiry **2026-11-29** remain unchanged.

The official read-only Koji response identifies successful
[build 3125685](https://koji.fedoraproject.org/koji/buildinfo?buildID=3125685),
completed 2026-10-22, and immutable Fedora dist-git commit
`976ba3962840960381a9e0e3122613043a0ba44f`.
[RPM 49196089](https://koji.fedoraproject.org/koji/rpminfo?rpmID=49196089)
binds the x86_64 core output to that build. Its actual `LICENSE` header agrees
with the core subpackage in the
[exact spec](https://src.fedoraproject.org/rpms/util-linux/raw/976ba3962840960381a9e0e3122613043a0ba44f/f/util-linux.spec):
`GPL-2.0-only AND GPL-2.0-or-later AND BSD-2-Clause AND BSD-3-Clause AND BSD-4-Clause-UC AND LicenseRef-Fedora-Public-Domain`.
The corresponding ordered-expression fingerprint remains
`license:bb3f33b374637fdc1c0f31661b684339a87dd1dcb6096980313eb8ddaa14b0c5`.

The spec applies ten source-RPM patches through `%autosetup -p1`. Review of all
ten diffs found changes to libmount, fileutils, nsenter, login, wall, a build
configuration and mount documentation. They do not change `COPYING`,
`include/xalloc.h`, `lib/colors.c` or the license notices. The core subpackage
continues to install `Documentation/licenses/*`. Its ten actual binary-RPM
notice files match every path, byte count and SHA-256 in the earlier `N15` set,
including the additional copied EUPL text. Their presence alone does not
establish that a component bearing each copied license is shipped in this
subpackage; the complete RPM aggregate remains preserved.

The new source archive's `COPYING`, `include/xalloc.h` and `lib/colors.c` match
the earlier `S055`–`S057` hashes exactly. The two helper files still state
their public-domain/no-copyright context; `COPYING` retains GPL version 2.

| Inspected input | SHA-256 |
| --- | --- |
| Binary RPM | `c43c4af8d24c649f205f3e7393082ec902f2edbd5207c0ea21cec87c56052c6e` |
| Source RPM | `f08d25ec16a5cad34eb9fa0125311978e1278a3e4f64500e76f5a3c3dbb1e3b6` |
| Source archive | `e596083744e746be7d2823b62b43f4418dd7bf56303b4dc09e6fe8112fe3d7ed` |
| Spec | `ec9922eddb6d1d1c8b68d0fba539d29dbd2ad30ecf8ef778d8366b1943a85832` |
| `COPYING` | `8177f97513213526df2cf6184d8ff986c675afb514d4e68a404010521b880643` |
| `include/xalloc.h` | `117ca39cba8d4465be1820f21f1f140c4f761d483120e7a7764bb2f106572438` |
| `lib/colors.c` | `dca0d71e286cd7621132199257a87f91f76cad1361595b48a70049539c485450` |

This inspection used retained primary-HTTPS metadata and payloads without
executing package scripts or source code. It makes no independent detached RPM
signature-verification claim. The immutable build identity and inspected bytes
support this package-specific context; the URLs alone are insufficient.

Before admitting a refreshed image, its actual inventory must independently
provide the exact PURL and complete ordered declaration, and its bound runtime
notice evidence must agree with the reviewed context. The automatic ledger
matcher checks scanner, PURL and fingerprint. It does not compare the committed
notice/source hashes; that comparison remains explicit review work. This
assessment adds no globally allowed term and grants no vulnerability exception,
image-security pass, runtime proof, signing result or release authorization.
The valid 2.41.5 license-context row remains for immutable frozen reference
tests and evidence; its presence does not waive the old package's CVE findings.

## Current vim 9.2.1202 assessment — 2026-10-19

The canonical packages `vim-data` (noarch) and `vim-minimal` (x86_64) changed from
`2:9.2.1129-1.fc44` to `2:9.2.1202-1.fc44` when the runtime package layer was
rebuilt from the Fedora 44 repositories (the layer cache no longer held the
2026-10-10 transaction), observed in
[CI run 39212373766](https://github.com/swiftraccoon/simplestChat/actions/runs/39212373766).
Their **exact 9.2.1202-1 PURLs replace the 9.2.1129-1 scopes** in the active
ledger. The 24 other assessments (20 original entries, the three glibc release-9
entries and the tzdata 2026e entry retained separately) remain unchanged. The
[new evidence](license-evidence/fedora-vim-2026-10-19.json) records this separate
source review; the original evidence remains byte-for-byte historical. Owner
`swiftraccoon` and expiry **2026-11-29** remain unchanged.

Both packages retain the complete declaration `(Vim AND LGPL-2.1-or-later AND MIT
AND GPL-1.0-only AND (GPL-2.0-only OR Vim) AND Apache-2.0 AND BSD-2-Clause AND
BSD-3-Clause AND GPL-2.0-or-later AND GPL-3.0-or-later AND OPUBL-1.0 AND
Apache-2.0 WITH Swift-exception)` and fingerprint
`license:d40108afa2b4493cd6b9aa96c8d5709f0e5c0209d1548bbb5817c869d7c654b0`. Only
the Syft declaration's provenance layer digest changes. No term is removed from
the declaration and no license is added to the global allowlist; the Open
Publication context is unchanged and remains limited to documentation without
section VI options.

### Exact source and notice comparison

The official read-only Koji `getBuild` response identifies successful
[build 3122379](https://koji.fedoraproject.org/koji/buildinfo?buildID=3122379),
`vim-9.2.1202-1.fc44`, completed 2026-10-16, and Fedora dist-git commit
`b432bbc9eb0a935c8e486646632e7940c1c054a9`; Bodhi update `FEDORA-2026-d59fbe5923`
reached stable on 2026-10-18. The
[immutable spec](https://src.fedoraproject.org/rpms/vim/raw/b432bbc9eb0a935c8e486646632e7940c1c054a9/f/vim.spec)
differs from the reviewed 9.2.1129 spec (commit
`0a97d98c98a7362617ad826630b95df9d782d524`, bound by Koji build 3108417) outside
`%changelog` only in the patch level and a new pixman build dependency
(`BuildRequires: pkgconfig(pixman-1)`, `--enable-pixman` for the two full
configurations and `--disable-pixman` for the minimal configuration that
produces `vim-minimal`); its License line, Source entries, notice installation
and subpackages are unchanged. The commit's sources manifest binds
`vim-9.2-1202.tar.bz2` by SHA-512; the archive was downloaded over HTTPS from the
Fedora lookaside and matches. Its `LICENSE` member (5,021 bytes, SHA-256
`0b3f1f330cb1b179bb17c7c687d4cec601e0aa3462bc7f890ad4c3888d37d720`) is
byte-identical to the installed `/usr/share/licenses/vim-data/LICENSE`, which
matches its RPM digest and the 9.2.1129 review, and its `runtime/doc/usr_01.txt`
(SHA-256 `2fccea6a8ee57f1d5d422a5a18d45d02962535dcb5717d914a170df9a708e7e6`) is
byte-identical to the reviewed 9.2.1129 manual and to the upstream `v9.2.1202`
tag, so the Open Publication License statement without section VI options is
unchanged. The pinned Fedora legal data `OPUBL-1.0.toml` (commit `cbd8b74c`) was
re-fetched and still lists `vim` among the documentation exceptions. No
downloaded code was executed.

| Package | Context and retained evidence |
| --- | --- |
| vim-data | Same declaration and fingerprint as 9.2.1129; archive LICENSE and manual re-checked by hash against the installed notice, the historical notice and the upstream tag. Fedora's documentation-only Open Publication exception still applies; every software term is retained. |
| vim-minimal | Same exact source RPM and aggregate as vim-data; the retained notice is vim-data's software LICENSE. pixman is enabled only for the full configurations and disabled for the minimal build, so no new linked component is inferred. The minimal binary is not treated as governed by the documentation license. |

### Artifact binding and limits

The evidence is [artifact 12168437967](https://github.com/swiftraccoon/simplestChat/actions/runs/39212373766/artifacts/12168437967)
of that run (1,803,957 bytes; its SHA-256 matches GitHub's artifact digest). Its
`outcome.json` binds the runtime notice report, runtime proof and SPDX document
by hash, and the independent Syft report agrees on image ID, revision and the
ordered declaration. That retained image check **failed**: its runtime proof and
vulnerability verdict passed, its license verdict blocked exactly these two
changed scopes before the review and none after it, and its secret verdict
blocked two rpm-database regions that the
[separate secret review](fedora-rpm-secret-review.md) covers. This assessment
does not relabel the retained run as successful or supply a signed
passing-release attestation. Ledger matching remains exact **PURL plus
fingerprint**; source and notice hashes record review evidence, not additional
automatic matching fields.

## Current tzdata 2026e assessment — 2026-10-10

The canonical noarch package `tzdata` changed from `2026c-2.fc44` to
`2026e-1.fc44` with the 2026-10-10 Fedora package refresh
(`FEDORA_REFRESH_EPOCH`), observed in
[CI run 38072015598](https://github.com/swiftraccoon/simplestChat/actions/runs/38072015598).
Its **exact 2026e-1 PURL replaces the 2026c-2 scope** in the active ledger. The
25 other assessments (22 original entries and the three glibc release-9 entries
retained separately) remain unchanged. The
[new evidence](license-evidence/fedora-tzdata-2026-10-10.json) records this
separate source review; the original evidence remains byte-for-byte historical.
Owner `swiftraccoon` and expiry **2026-11-29** remain unchanged.

The package retains the complete declaration
`LicenseRef-Fedora-Public-Domain AND (GPL-2.0-only WITH ClassPath-exception-2.0)`
and fingerprint
`license:adb0ac3b20b5f933623670fd873e969dbac77eadd946649c0b7683e0c87b6f82`. Only
the Syft declaration's provenance layer digest changes. No term is removed from
the declaration and no license is added to the global allowlist.

### Exact source and notice comparison

The official read-only Koji `getBuild` response identifies successful
[build 3114496](https://koji.fedoraproject.org/koji/buildinfo?buildID=3114496),
`tzdata-2026e-1.fc44`, completed 2026-10-06, and Fedora dist-git commit
`64d594762ddecc2a65d9d5b7ee635a396f0dcf26`; Bodhi update `FEDORA-2026-7d957ce87d`
reached stable on 2026-10-08. The
[immutable spec](https://src.fedoraproject.org/rpms/tzdata/raw/64d594762ddecc2a65d9d5b7ee635a396f0dcf26/f/tzdata.spec)
differs from the reviewed 2026c-2 spec (commit
`51f4bc555c69c04300c38945d13ed00657d7f150`) only in its Version, release-version
defines and Release lines plus two changelog entries; its License line, Source
entries, notice installation and subpackages are unchanged. The commit's sources
manifest binds `tzdata2026e.tar.gz`, `tzcode2026e.tar.gz` and the unchanged
`javazic-1.8-37392f2f5d59.tar.xz` by SHA-512; all three were downloaded over
HTTPS from IANA and the Fedora lookaside and match. The IANA archive's `LICENSE`
member (252 bytes, SHA-256 `0613408568889f5739e5ae252b722a2659c02002839ad970a63dc5e9174b27cf`)
is byte-identical to the installed `/usr/share/licenses/tzdata/LICENSE`, which
matches its RPM digest and the 2026c-2 review. No downloaded code was executed.

| Package | Context and retained evidence |
| --- | --- |
| tzdata | Same declaration and fingerprint as 2026c-2; exact IANA/code/javazic source hashes and the installed notice re-checked against the new commit. The Java compiler still supplies the GPL/ClassPath source context; `tzdata-java` and Java payload paths remain absent from the runtime RPM inventory. No generated-output licensing conclusion is inferred. |

### Artifact binding and limits

The evidence is [artifact 11678000632](https://github.com/swiftraccoon/simplestChat/actions/runs/38072015598/artifacts/11678000632)
of that run (1,824,381 bytes; its SHA-256 matches GitHub's artifact digest). Its
`outcome.json` binds the runtime notice report, runtime proof and SPDX document
by hash, and the independent Syft report agrees on image ID, revision and the
ordered declaration. That retained image check **failed**: its runtime proof and
vulnerability verdict passed, while its license verdict blocked exactly this one
changed scope before the review and none after it. This assessment does not
relabel the retained run as successful or supply a signed passing-release
attestation. Ledger matching remains exact **PURL plus fingerprint**; source and
notice hashes record review evidence, not additional automatic matching fields.

## Current glibc release-9 assessment — 2026-10-01

The three canonical amd64 packages `glibc`, `glibc-common` and
`glibc-minimal-langpack` changed from `2.43-8.fc44` to `2.43-9.fc44` in
[CI run 36804977075](https://github.com/swiftraccoon/simplestChat/actions/runs/36804977075).
Their **exact release-9 PURLs replace the three release-8 scopes** in the active
ledger. The 23 other assessments below remain unchanged. The
[new evidence](license-evidence/fedora-glibc-2026-10-01.json) records this separate
source review; the original evidence remains byte-for-byte historical.
Owner `swiftraccoon` and expiry **2026-11-29** remain unchanged.

All three retain the complete, ordered declaration and fingerprint
`license:30642b306924ce375ecb58acd5513b6bf1b01d94b18a6cfbde3817bc0871424c`.
Only the original Syft declaration's provenance layer digest changes. No term is
removed from the aggregate and no license is added to the global allowlist.

### Exact source and notice comparison

The official read-only Koji `getBuild` response identifies successful
[build 3110438](https://koji.fedoraproject.org/koji/buildinfo?buildID=3110438),
`glibc-2.43-9.fc44`, and Fedora dist-git commit
`8e9e7eb6e4f312296c6fc451b8e0ca1049725391`. The
[immutable spec](https://src.fedoraproject.org/rpms/glibc/raw/8e9e7eb6e4f312296c6fc451b8e0ca1049725391/f/glibc.spec)
changes only the upstream snapshot, Fedora release and changelog relative to the
reviewed release-8 spec. Its license expression, notice installation, subpackages
and exact shared-package dependencies remain unchanged. All seven auxiliary
source files and four Fedora patch files are byte-identical between those
immutable commits.

The downloaded `glibc-2.43-71-g9cda6fc96a.tar.xz` archive matches the SHA-512 in
the [exact Fedora source manifest](https://src.fedoraproject.org/rpms/glibc/raw/8e9e7eb6e4f312296c6fc451b8e0ca1049725391/f/sources).
Its four regular notices match both the current image and historical review,
and `COPYING.LIB` still links to `COPYING.LESSERv2`. The unchanged
`manual/libc.texinfo` retains its invariant sections and cover-text terms.
`glibc-doc` is absent from this image's runtime inventory; that absence does not
remove terms from the recorded aggregate.

The [exact upstream delta](https://sourceware.org/git/?p=glibc.git;a=commitdiff_plain;h=9cda6fc96abd035d9cbe68482138d4a78a51a7d5;hp=bc95068f5f9d7f57d0f01757fed0900893b122b8)
changes 40 paths without changing the notices or manual. Four added regression
test files carry the existing FSF LGPL-2.1-or-later form; no changed license grant
on runtime source files was found. The retained evidence records source-response,
archive, member, patch and delta hashes. Sources were read over primary HTTPS;
no downloaded code was executed and no detached RPM signature or reproducible
build verification is claimed.

| Exact release-9 package | Reviewed context |
| --- | --- |
| glibc | Owns four verified regular notices plus the verified `COPYING.LIB` link. Retain the entire software/documentation declaration and manual context. |
| glibc-common | Same source and declaration. The exact Fedora spec requires matching glibc, which supplies the observed shared notice set. |
| glibc-minimal-langpack | Empty metapackage in both the spec and observed RPM file inventory. Its exact glibc/common dependencies supply the verified shared notices. |

### Artifact binding and limits

[Artifact 11137861810](https://github.com/swiftraccoon/simplestChat/actions/runs/36804977075/artifacts/11137861810)
comes from source revision `4839ebcc194e2a03b5653a720a6e9c39b64565ca`.
The downloaded 1,836,792-byte artifact ZIP has SHA-256
`b4797374b470c1e22d3c7afc122c476d22f5038cd7daca75ba093dabeba140d8`,
matching GitHub's artifact metadata. All 18 regular members were compared
byte-for-byte. Its outcome binds the notice
report and SPDX document. The independent Syft report agrees on image ID,
revision, layers, exact package PURLs and ordered declarations. The evidence
retains all corresponding hashes and the CI-reported exported-image archive hash;
the image archive itself was not separately downloaded for this review.

That retained image check **failed**: its runtime proof passed, while its license
verdict blocked exactly these three changed package scopes and its independent
secret check also failed. This assessment does not relabel the retained run as
successful or supply a signed passing-release attestation. A fresh canonical
check must pass all gates. Ledger matching remains exact **PURL plus fingerprint**;
source and notice hashes record review evidence, not additional automatic
matching fields. Changed source, notice or distribution context still requires
review, and all notice/source/relinking/attribution obligations below remain.

## Original 2026-09-30 assessment — historical observation

Reviewed **2026-09-30** by an agent under the owner-authorized security rollout
for `swiftraccoon`; review expiry is **2026-11-29**. This is an explicit technical
scanner-policy assessment of the exact canonical amd64 package records in the
[retained evidence](license-evidence/fedora-runtime-2026-09-30.json).
It accepts 25 contextual declarations and the observed x86_64 `libtool-ltdl` raw
record through individual `image-license` entries. It introduces no global
license allowance or automatic exception importer.

The canonical CI image check **failed** with `image_runtime_rpm_owner`, after
collecting notice evidence and before its runtime/VEX and license verdicts.
The independent, read-only license sub-verdict has 26 blocked records before this
review and zero afterward; its 28 reviewed findings include two existing exact
public-key and static-runtime records. This does **not** make that image check,
VEX assessment, signing job or release pass.

The evidence comes from [CI run 36738045459](https://github.com/swiftraccoon/simplestChat/actions/runs/36738045459),
[artifact 11109374252](https://github.com/swiftraccoon/simplestChat/actions/runs/36738045459/artifacts/11109374252),
for source revision `629991a568d6ef6fae363d770dce15cbfe9b6f02`.
The CI outcome binds the notice report, which binds the exact SPDX document.
The retained Syft report independently agrees on image ID, source revision,
layers and the reviewed ordered declarations. Its separate digest is retained;
the outcome does not directly bind that Syft file. The archive hash below is
reported by CI; this review did not separately download and rehash the archive.

| Observed artifact | SHA-256 |
| --- | --- |
| Image configuration / image ID | `6f3b0661ae0462644633bdc8461c24a1207e31eae68c5c9c23381bb499a53da6` |
| Exported archive, as recorded by CI | `d13a30592bad946a7cb44e1d437733bd3bf6d5f73c11256934438d227ee356e1` |
| Runtime notice report | `69443c8d8ff5713c4ece90ba6deebd2c06f96707adf356130b18381e3c1d415a` |
| SPDX document | `fcbccded6fa16d071e4b6e07aafb88ecda1cdd4fe2b12853f220630e9aeccd9e` |
| Syft document | `148135ae11154d93d82aede243cdbd2eeb78e9c71dd649b9b16c0d5e4553cd90` |

This review explains package-wide license declarations that need specific
context. It does not add licenses to a global allowlist, relabel RPM metadata,
license the application, or establish complete redistribution compliance.
Unexecuted files can retain license obligations. Preserving notices is necessary
but does not, by itself, satisfy source availability, compilation, attribution,
documentation, or other applicable conditions. Changes to distribution require
separate review.

### Evidence and identity

The evidence separates package identities, original ordered Syft declarations,
required notice sets, and primary sources. Repeated declarations and shared
notices appear once and are referenced by ID. Every declaration retains its raw
record SHA-256 and current policy fingerprint. The 25 contextual declarations are complete expressions: their active
fingerprint is `license:` plus the hash of the exact ordered, parenthesized
expression. The raw `libtool-ltdl` record instead uses the maintained
`license-raw-v2:` identity, preserving every field and array order while replacing
only a validated location layer digest with the image-layer marker. Original raw
record hashes remain separate provenance; they are not alternate approvals.

Upstream/Fedora source bytes were fetched over primary HTTPS and rehashed. Exact
Koji successful-build records bind the six specifically investigated Fedora
releases to immutable dist-git commits. The associated source manifests bind
source archives by SHA-512 where recorded. No independent detached RPM or release
signature verification is claimed. Sources cited through a mutable branch or
version tag remain bound to the reviewed byte hash; the URL alone is insufficient.
No package scripts or downloaded source code were executed during this review.

The canonical notice report accounts for regular-file bytes and image-confined
notice symlinks. All 45 unique contextual notice expectations and the additional
libtool notice matched; shared owners have exact observed PURLs. The six rootfiles
payload SHA-256 values also matched the canonical SPDX file records. Packages without notices require an identified shared owner or specific
payload context. Absence of a notice is not a permission. The evidence's
`noticeSets` record exact image paths, lengths and hashes; `sources` retain exact
URLs, source revisions and byte hashes without workstation paths or raw file text.

### Package-specific findings

| Packages | Canonical version | Context and retained evidence |
| --- | --- | --- |
| coreutils, coreutils-common | 9.10-5.fc44 | Software/documentation aggregate. The official manual has no invariant sections or cover texts. The exact spec requires matching coreutils-common, which retains the release-matching COPYING notice. |
| filesystem | 3.18-52.fc44 | Koji resolves the autorelease source identity. Metadata has 1,551 directories, 15 links and six zero-byte ghost placeholders, with no regular-file payload. The source also contains layout-maintenance Lua scriptlets. Review remains specific to this package's public-domain declaration. |
| glibc, glibc-common, glibc-minimal-langpack | 2.43-8.fc44 | Exact Fedora release-8 source and shared-notice dependencies are established. Minimal-langpack is an empty metapackage. Four regular notices match upstream; COPYING.LIB resolves to the retained LGPL notice. The manual has invariant sections and cover texts, and its glibc-doc package is absent from the observed runtime RPM inventory. |
| gmp | 1:6.3.0-5.fc44 | Four notices match the exact release. The manual has required cover texts despite no invariant sections; its owner is gmp-devel, absent from the observed runtime RPM inventory. Preserve the declared software/documentation aggregate. |
| grep | 3.12-3.fc44 | Exact release manual has no invariant or cover texts; COPYING matches. Preserve the GPL/LGPL/GFDL aggregate. |
| gzip | 1.14-2.fc44 | Retain both GPL and GFDL notices. Upstream manual wording says 1.3-or-later while RPM declares 1.3-only; preserve the observed declaration. |
| libevent | 2.1.13-1.fc44 | Exact current tag and Fedora spec identify BSD, ISC and explicit public-domain DNS portions. Installed LICENSE matches. The earlier 2.1.12 package is outside this review. |
| libfsverity | 1.6-4.fc44 | Installed LICENSE matches upstream MIT text. Fedora's automatically converted Callaway label remains unchanged; this does not permit arbitrary Callaway declarations. |
| libgcc, libgomp, libstdc++ | 16.2.1-2.fc44 | Exact GCC revision and runtime-exception context retained. Require the shared libgcc notice set and complete Fedora aggregate. Runtime exception and redistribution conditions are not discharged by this review; a shared-notice requirement does not invent a package dependency. |
| libselinux | 3.11-2.fc44 | Exact Fedora source and four patches checked. LICENSE matches upstream; recorded patches leave it unchanged and new hash source retains public-domain attribution. |
| libxcrypt | 4.5.2-3.fc44 | The exact recorded Fedora patch's two LICENSING hunks reconstruct all 6,148 installed bytes without fuzz. AUTHORS and COPYING.LIB match upstream unchanged. Added test/Autoconf attributions remain intact. |
| popt | 1.19-10.fc44 | Retained MIT notice and exact upstream public-domain hashing implementation explain the two-part declaration; neither term is removed. |
| readline | 8.3-4.fc44 | Manual has no invariant or cover texts; retain software COPYING/USAGE and the full declared aggregate. |
| rootfiles | 9.0-6.fc44 | No dedicated notice. Six exact template payload hashes establish the reviewed content context for Fedora's named noncopyrightable classification. All six hashes match canonical SPDX; ghost entries are not verified content. |
| setup | 2.15.0-28.fc44 | The installed COPYING explicitly supplies the package's public-domain statement. Exact notice bytes provide the evidence; no separate upstream tag is inferred. |
| tzdata | 2026c-2.fc44 | Exact IANA/code/javazic source hashes checked. The Java compiler supplies concrete GPL/ClassPath source context; the separate Java package and Java payload paths are absent from the observed runtime RPM inventory. No generated-output licensing conclusion is inferred. |
| util-linux-core | 2.41.5-1.fc44 | Specific tagged helpers supply public-domain context. Retain all ten notices and the complete aggregate; a copied notice alone does not establish that its corresponding component is shipped. |
| vim-data, vim-minimal | 2:9.2.1129-1.fc44 | Exact manual and pinned Fedora Vim-specific review support only Open Publication documentation without section VI options. Software LICENSE is separately retained in vim-data and required for the same-source minimal package. |
| libtool-ltdl | 2.5.4-10.fc44 | Exact raw LGPLv2+ declaration, pinned Fedora abbreviation review and 26,419-byte COPYING.LIB hash match the observed x86_64 package. Preserve its unparsed scanner record; no synthetic SPDX declaration is substituted. |
| xz | 1:5.8.2-2.fc44 | Exact COPYING distinguishes 0BSD code, GPL scripts and public-domain documentation/translation portions. Preserve the package-wide aggregate rather than substituting the library-only license. |

### Assessment and continuing conditions

All 25 source-context candidates matched the actual canonical package versions,
source RPMs, epochs, raw declaration semantics, current fingerprints, required
notices and shared owners. Every canonical PURL was read from the actual
inventory and cross-checked against SPDX; none was constructed by changing an
ARM architecture string. The canonical filesystem metadata digest also matches
all 1,572 reviewed entries. The empty glibc metapackage and absence of the named
manual/Java RPMs were independently rechecked on this image.

The additional `libtool-ltdl` scope replaces the provisional ARM entry in the
[earlier raw-declaration review](fedora-rpm-license-review.md); the historical
observation remains evidence, not an active compatibility allowance. Its raw
fingerprint and exact notice bytes match that prior assessment. The existing
architecture-neutral Fedora public-key record already matches this image.
The existing x86_64 [static libstdc++ review](fedora-libstdcxx-review.md), previously
identified as a same-source policy inference, is now supported by the actual
canonical package and native-receipt observation. Its scope and fingerprint stay
unchanged; the legitimate separate ARM static-runtime review is preserved.

Each new entry is bound to one observed package PURL, one current fingerprint,
the owner, this review and the fixed expiry. The maintained ledger automatically
matches **PURL and fingerprint**; the image, source and notice hashes in this
review preserve its evidence and are not additional runtime matching fields.
A changed notice or source context therefore requires fresh review even if a
scanner emits the same identity. This review neither permits alternate historical
fingerprints nor authorizes automatic renewal.

Retain the complete notices and applicable source, relinking, attribution,
documentation and distribution conditions. This assessment does not determine
that every obligation for public redistribution is fulfilled, and application
`publish = false` is not a license grant. The image's failed runtime proof and
all other security/release gates remain independent requirements.
