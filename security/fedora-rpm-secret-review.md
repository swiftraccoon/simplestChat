# Fedora RPM database secret findings

## December 5 runtime package transaction

CI run 47478882166 blocked four `generic-api-key` regions in the RPM database written by the
runtime package installation. A local replay authenticated the public package filenames and
accounted for every byte of all four regions. Removing the two Vim RPMs changed the database.
The revised transaction produced three regions, one of which also appeared in the failed build.
The ledger reviews those three exact regions. [Hosted run](https://github.com/swiftraccoon/simplestChat/actions/runs/47478882166)
and [redacted evidence](secret-evidence/fedora-rpm-2026-12-05.json).

| Complete match fingerprint | Bytes | Historical replay | Revised replay | Covered bytes |
| --- | ---: | ---: | ---: | --- |
| `9e777c38…` | 57 | page 1644 | absent | 25 public filename bytes, two row-identifier bytes, four freeblock-header bytes and 26 bytes from the base filename and row identifier |
| `53f6eec7…` | 58 | page 1647 | absent | 50 filename bytes, four row-identifier bytes, one payload-length byte and three record-header bytes |
| `f547e2f1…` | 58 | page 2144 | absent | Same byte counts from two adjacent records |
| `4c192870…` | 65 | page 2438 | page 2424 | 29 filename bytes, two row-identifier bytes, four freeblock-header bytes and 30 bytes from the base filename and row identifier |
| `a53469a6…` | 58 | absent | page 1647 | 50 filename bytes, four row-identifier bytes, one payload-length byte and three record-header bytes |
| `65a0a82f…` | 58 | absent | page 2134 | Same byte counts from two adjacent records |

The hosted security ZIP matched GitHub's SHA-256 and size. It retained hashes, resolved
coordinates and inventory for layer `sha256:18ef5e6e…b572a`. Its RPM database bytes were
unavailable. Both bounded Linux/amd64 replays used the Dockerfile's Fedora 44 image index
at `sha256:43b29f65…45d80` and platform manifest `sha256:be9d65e2…bbd19`.
The historical transaction reproduced all 148 hosted RPM identities and all four complete
match lengths and digests. Two matches moved vertically in the projection. The transaction
from revision `588697c4` removed Vim before upgrading and installed exactly the other 146 RPM
identities. Each database passed SQLite's read-only integrity check. Gitleaks 8.30.1 scanned
the repository's printable projection with the image policy's arguments and full redaction.
The maintained resolver identified each complete match and its bytes occurred once.

Every region is on a leaf page of the `Basenames_key_idx` index. The live row identifier
joins the filename to its owning package and file index. Each full path matches the signed
`fedora-gpg-keys` 44-2 binary RPM header. Both the binary RPM and its `fedora-repos` source RPM
passed OpenPGP signature and payload digest verification against the Fedora 44 key in the
digest-pinned base. Freeblock content inside the two affected spans matches surviving bytes
of live `fedora-gpg-keys` 44-1 records in that immutable base database. Its SHA-256 matches
the hosted base database. This accounts for each projected byte as a public filename or
SQLite structure. [Fedora signed build](https://kojipkgs.fedoraproject.org/packages/fedora-repos/44/2/data/signed/6d9f90a6/).

Ten reviewed November database fingerprints disappeared and were retired. The three other
upper-layer files containing four continuing findings retained their complete file digests.
The three active database records retain the 2027-02-20 expiry and each requires the exact
layer path, rule, projection format, span length and span SHA-256. The revised observation
covers the locally reproduced package transaction. The hosted production image gate still
has to scan the assembled image for its own revision.

## Seven database regions after the November 24 refresh — 2026-11-24

An installer-script change missed the image layer cache in
[CI run 45356620708](https://github.com/swiftraccoon/simplestChat/actions/runs/45356620708)
(revision `f32e69905e5b224f60844503a6927e553057b38e`). Its rebuilt dnf-upgrade layer
(`001/`, layer
`sha256:b4021e52c6161bca1c0398c33644d3d2597d0d1ec8faebd6a85d953d60b75326`; the 48
transaction packages carry install time 2026-11-24 08:32 UTC) failed the secret check
with seven blocked regions, all in `001/usr/lib/sysimage/rpm/rpmdb.sqlite`.
[CI run 45371262558](https://github.com/swiftraccoon/simplestChat/actions/runs/45371262558)
(revision `d10ccb1319b155fbcc7fe050271d8cadc629cac1`, image
`sha256:523055671bd1825ac3328cbf088b0f290082ce382da81cfff42c7d44fd114927`) reused that
layer and blocked the same seven fingerprints. Twenty-two reviewed regions recurred and
stayed waived: the 15 base-layer (`000/`) regions, the four tpm2-tss and `magic.mgc`
regions in byte-identical files, and three of the nine database regions of 2026-11-11.
The [new evidence](secret-evidence/fedora-rpm-2026-11-24.json) records the complete
current layer-001 observation, 14 regions, and supports seven new exact records, one per
complete region. The other six database regions of 2026-11-11 do not occur in this
image; per the dormancy rule they are removed from the active ledger and stay historical
in the tests. Owner `swiftraccoon` and expiry **2027-02-20** are unchanged.

Against the 2026-11-11 canonical inventory, eight of the 148 runtime packages moved: the
five dnf5 packages and `librepo`, which the 2026-11-15 refresh had already moved, and
newly `libnghttp3` 1.19.0-1.fc44 and `tpm2-tss` 4.1.6-1.fc44. `fedora-gpg-keys` stays
44-2; the changed package set reshaped the rpm `Basenames` index again. No licence
record pins a moved package, and the run's licence check passed. The `tpm2-tss`
4.1.6-1.fc44 header records SHA-256 digests for both FAPI profiles that equal the layer
files, which are byte-identical to the files reviewed on 2026-11-08, so their regions
keep their records.

This review examines the canonical database directly. A temporary public-certificate
repository variable let the opt-in Rust owner encrypt only that retained file in run
45371262558 with OpenSSL CMS AES-256-GCM and RSA-OAEP with SHA-256. Its manifest joins the
revision, run, public recipient, ciphertext and plaintext hashes. The ciphertext matches
the manifest, and the decrypted database (9,904,128 bytes) equals the manifest and the
file that the image tier hashed in the run's security artifact (`14910031403`, 1,818,996
bytes, SHA-256 equal to GitHub's digest). The private key stayed outside GitHub; the
temporary variable was removed and its absence confirmed. The regenerated projection
equals the canonical one, and the pinned Gitleaks 8.30.1, run with the tier's exact
arguments over it, reports exactly the run's ten database findings at the same
coordinates; each complete region occurs once. No replay was built. The read-only
integrity check of the database and the quick check of the immutable base database
(`93e5a500…`, byte-identical to this image's own `000/` copy) are `ok`.

**Structure of the seven regions.** Every byte lies in a leaf page of the
`Basenames_key_idx` index (pages 1643, 1644, 1647 and 1648) and is accounted for as a
live index record (payload size, record header, filename key, serialized row identifier)
or as a freeblock (four header bytes and surviving content); no byte lies in a package
header blob or a digest index. Every live record is a `fedora-gpg-keys` 44-2 key filename.
The `/etc/pki/rpm-gpg/` records have the same filename and full path live under version
44-1 in the base database; the `/usr/share/pki/rpm-gpg/` records have their filename live
there under `/etc/pki/rpm-gpg/`, the only key directory 44-1 ships. A freeblock's content is
the remainder of a deleted index record: its key and row-identifier bytes after the four
bytes the freeblock header overwrote. Each remainder equals the key and row identifier of
the base row that holds the live record's filename and full path, a 44-1 file the upgrade
replaced.

| Fingerprint | Bytes | Accounted structure |
| --- | --- | --- |
| `5d27b062…` | 59 | 26-byte live filename, 2 row-identifier bytes, 4 freeblock-header bytes, freed 26-byte key and its 1-byte row identifier |
| `026de375…` | 57 | 25-byte live filename, 2 row-identifier bytes, 4 freeblock-header bytes, freed 25-byte key and its 1-byte row identifier |
| `38bb7c7f…`, `529811dc…`, `7d0eca7a…` | 58 each | two adjacent live `/usr/share/pki/rpm-gpg/` records: 26-byte filename and 2 row-identifier bytes, then 1 payload-size byte, 3 record-header bytes, 24-byte filename and 2 row-identifier bytes |
| `3440ea83…`, `966ccea4…` | 62 each | 28-byte live filename, 2 row-identifier bytes, 4 freeblock-header bytes, freed 28-byte key (its row identifier lies after the match) |

In two of the seven regions (`3440ea83…`, `966ccea4…`) the detector's candidate is a
filename. In the other five it is a filename followed by that record's row-identifier
bytes, which are printable in the projection. These are public package filenames and
SQLite index metadata, not issued credentials or private keys. Candidate text, filenames
and raw matches stay private; only digests, lengths, coordinates and structure are
committed.

The three recurring database records (`2b514538…`, `bc90683a…`, `ad1c986e…`) and the
four tpm2-tss and `magic.mgc` records are unchanged; the new evidence repeats their
complete spans and, for the database regions, their structure in this database.

**Limits.** The canonical image check **failed** and is not relabelled. The full
canonical archive was not retained; the database comes from the encrypted diagnostic and
binds to the scanned file by SHA-256 and size. Every finding outside these exact complete
regions remains blocking: no path, package or rule exemption and no expiry renewal. A
fresh canonical image gate is required before signing or deployment, and the Fedora
repositories may move again before that build.

## Eight database regions after the November 11 refresh — 2026-11-11

The rebuilt dnf-upgrade layer (`001/`, layer
`sha256:0db4134d20c936b475be6ded5bcb2c41d6234faec308285999a2bfcf7856e17a`) in
[CI run 42952247902](https://github.com/swiftraccoon/simplestChat/actions/runs/42952247902)
(revision `fabe1e1cf456e56741aab57162e74546a6afc3bb`, image
`sha256:b463639cdb63f29908715b54a02d850fa2cba57078f030cdb0b110c2ff36f1a7`) failed
the secret check with eight blocked regions, all in
`001/usr/lib/sysimage/rpm/rpmdb.sqlite`. Twenty reviewed regions recurred and
stayed waived: the 15 base-layer (`000/`) regions, the four tpm2-tss and
`magic.mgc` regions of 2026-11-08 in byte-identical files, and one of that
review's four database regions. The
[new evidence](secret-evidence/fedora-rpm-2026-11-11.json) records the complete
current layer-001 observation, 13 regions, and supports eight new exact
records, one per complete region. The other three database regions of
2026-11-08 do not occur in this image; per the dormancy rule they are removed
from the active ledger and stay historical in the tests. Owner `swiftraccoon`
and expiry **2026-11-29** are unchanged.

The trigger is the `vim` update to 9.2.1302-2.fc44 (Bodhi
`FEDORA-2026-97b00a408b`, stable 2026-11-11): the new package set reshaped the
rpm `Basenames` index. The artifact (`13826507958`, 1,818,523 bytes, SHA-256
equal to GitHub's digest) holds no database bytes. A new bounded local replay
(two CPUs, 2 GiB, a 900-second deadline, the digest-pinned Fedora base and the
canonical runtime-base `dnf upgrade` plus `dnf install` transaction with the
same refresh epoch, on a private tmpfs storage root in the podman VM, from the
same Containerfile bytes as the 2026-11-08 replay; no application built or
executed) installed the same 148 runtime package identities as the canonical
SBOM. The replayed database has the canonical size (9,895,936 bytes) and a
different SHA-256. The pinned Gitleaks 8.30.1, run with the tier's exact
arguments over the maintained projection of the replayed database, reports nine
findings: the eight canonical blocked fingerprints and the recurring reviewed
one. Eight keep the canonical projection lines and one moves; every complete
match length and SHA-256 agrees. The three other layer-001 files are
byte-identical in the replay, the canonical image and the 2026-11-08 review, so
their four regions are carried over unchanged.

**Structure of the eight regions.** Every byte lies in a leaf page of the
`Basenames_key_idx` index and is accounted for as a live index record (payload
size, record header, filename key, serialized row identifier) or as a freeblock
(four header bytes and surviving content). Every live record is a
`fedora-gpg-keys` 44-2 key filename whose exact filename and full path are also
live under version 44-1 in the database of the digest-pinned Fedora base image
(`93e5a500…`, the same bytes as in the earlier reviews).
A freeblock's content is the remainder of a deleted index record: its key and
row-identifier bytes after the four bytes the freeblock header overwrote. Each
remainder equals the key and row identifier of one live row of the immutable
base database, a `fedora-gpg-keys` 44-1 file the upgrade replaced, and its key
equals the live filename beside it. The integrity check of the replayed
database and the quick check of the base database are `ok`.

| Fingerprint | Bytes | Accounted structure |
| --- | --- | --- |
| `7e9ab73f…` | 57 | 25-byte live filename, 2 row-identifier bytes, 4 freeblock-header bytes, freed 25-byte key and its 1-byte row identifier |
| `b7f7f08c…` | 61 | 27-byte live filename, 2 row-identifier bytes, 4 freeblock-header bytes, freed 27-byte key and its 1-byte row identifier |
| `055ef14c…`, `3ff5ba16…`, `3fcea596…` | 58 each | two adjacent live records: 26-byte filename and 2 row-identifier bytes, then 1 payload-size byte, 3 record-header bytes, 24-byte filename and 2 row-identifier bytes |
| `2b514538…` | 62 | 28-byte live filename, 2 row-identifier bytes, 4 freeblock-header bytes, freed 28-byte key (its row identifier lies after the match) |
| `bc90683a…` | 58 | 26-byte live filename, 2 row-identifier bytes, 4 freeblock-header bytes, freed 26-byte key (its row identifier lies after the match) |
| `4182a5c8…` | 65 | 29-byte live filename, 2 row-identifier bytes, 4 freeblock-header bytes, freed 29-byte key and its 1-byte row identifier |

In two of the eight regions (`2b514538…`, `bc90683a…`) the detector's candidate
is a filename. In the other six it is a filename followed by that record's
row-identifier bytes, which are printable in the projection. These are public
package filenames and SQLite index metadata, not issued credentials or private
keys. Candidate text, filenames and raw matches stay private; only digests,
lengths, coordinates and structure are committed.

The five recurring layer-001 records are unchanged: they keep their 2026-11-08
review and evidence, which stays retained, and the new evidence repeats their
complete spans.

**Limits.** The canonical image check **failed** and is not relabelled. The
full canonical archive and raw canonical database were not retained; the replay
binds to the canonical scanner bytes through the complete span digests. Every
finding outside these exact complete regions remains blocking: no path, package
or rule exemption and no expiry renewal. A fresh canonical image gate is
required before signing or deployment, and the Fedora repositories may move
again before that build.

## Eight layer-001 regions after the November 8 refresh — 2026-11-08

The rebuilt dnf-upgrade layer (`001/`, layer
`sha256:6c068615fcb8a6443458d2c163588564527536f50336d5763d04732a19c6fe4f`) in
[CI run 42453211328](https://github.com/swiftraccoon/simplestChat/actions/runs/42453211328)
(revision `8f00770ef9ea34ce0adb73132d6e597479241fef`, image
`sha256:b4b3dc32e864f92c17f0cb42062d7799c47d28e6556687f2eba4876691ca1af2`) failed
the secret check with eight blocked regions while the 15 reviewed base-layer
(`000/`) regions recurred and stayed waived. The
[new evidence](secret-evidence/fedora-rpm-2026-11-08.json) supports eight exact
records, one per complete region and exact layer path, reviewed individually
below. None of the six previously active layer-001 database regions occurs in this
image; per the dormancy rule they are removed from the active ledger and stay
historical in the tests. Owner `swiftraccoon` and expiry **2026-11-29** are
unchanged.

The artifact (`13606583207`, 1,816,845 bytes, SHA-256 equal to GitHub's digest,
21 members compared byte for byte) holds no database bytes; this run had no
encrypted database diagnostic. A new bounded local replay (two CPUs, 2 GiB, a
900-second deadline, the digest-pinned Fedora base and the canonical runtime-base
`dnf upgrade` plus `dnf install` transaction with the same refresh epoch, on a
private tmpfs storage root in the podman VM; no application built or executed)
installed the same 148 runtime package identities as the canonical SBOM. The
pinned Gitleaks 8.30.1, run with the tier's exact arguments over the maintained
projection of the four replayed layer-001 files, reports exactly the eight canonical
fingerprints and nothing else.

**TPM FAPI profiles (2 regions).** `tpm2-tss` 4.1.5-1.fc44 reinstalled
`P_ECCP384SHA384.json` and `P_RSA3072SHA384.json` in the upgrade layer. Both files
are byte-identical to upstream tpm2-tss 4.1.5 `dist/fapi-profiles/` and to the
4.1.3 base-layer files reviewed in [the base review](fedora-base-secret-review.md),
and each complete 110-byte match equals the reviewed base region: the public
48-byte SHA-384 `nvPublic.authPolicy` digest, not a secret authorization value.

**`magic.mgc` (2 regions).** `file-libs` 5.48-2.fc44 rewrote the compiled database.
The file differs from the 5.46 base copy, but the complete 899-byte and 3,482-byte
matches are byte-identical (length and SHA-256) to the reviewed base regions, and
file 5.48 `magic/Magdir/ssh` and `ssl` are byte-identical to 5.46. The regions hold
two and three PEM BEGIN markers from those recognition records, no END marker and
no encoded key payload.

**RPM database (4 regions).** All four occupy live `Basenames_key_idx` leaf pages
of the replayed database, whose read-only `PRAGMA integrity_check` passed; every
covered byte is index-cell structure or freeblock metadata, checked against page
bounds and cell/freeblock ownership. Every filename belongs to `fedora-gpg-keys`
44-2, which ships these signing-key files under both `/etc/pki/rpm-gpg/` and
`/usr/share/pki/rpm-gpg/`; every basename is also a live record of the
re-authenticated immutable base database (SHA-256
`93e5a50049dd109d2a3cc0b8d973897d4c4f511f0fb8c4a607daa72c303c0db6`, version 44-1).

| Fingerprint | Bytes | Structure |
| --- | ---: | --- |
| `image-match:4c5ae552…815812b` | 58 | Two live `/usr/share/pki/rpm-gpg/` records on page 1647: a 26-byte filename and two row-identifier bytes, then a payload-size varint, three record-header bytes, a 24-byte filename and its two row-identifier bytes; the candidate is that filename plus its row identifier. |
| `image-match:5c555c92…4da393fa` | 58 | The same two-record structure on page 1647 for another pair of key files. |
| `image-match:3789d4a1…1fc51b922` | 58 | One live `/etc/pki/rpm-gpg/` record (26 + 2 bytes) on page 1836, then the four-byte header and 26 surviving bytes of a 65-byte freeblock, a freed copy of the same filename; the candidate is the last header byte plus that copy. |
| `image-match:ad1c986e…2e1e50f` | 62 | One live record (28 + 2 bytes) on page 2003, then the four-byte header and 28 surviving bytes of a 34-byte freeblock equal to the live filename, which is the candidate; the shape of the 2026-10-29 regions. |

The replay database and projection differ from the canonical ones (transaction
timing shifts the four regions by 46 to 82 projection lines), but the complete
match bytes, lengths and SHA-256 digests agree. The structural interpretation
therefore applies to the replay and binds to the canonical scanner bytes through
the complete span digests, not through whole-file equality. Replaying the tier's
`secret_verdict` over the retained span report with the updated ledger blocks none
of the 23 regions; that offline replay is not a rerun of the image gate.

Each record binds the exact rule, original layer path, pinned scanner/projection
format, complete match length and SHA-256. A base-layer review does not approve
the same bytes at the `001/` path, a changed region, path, rule or format requires
a fresh review, and every additional finding remains blocking. No raw candidate,
filename or database bytes are published. The observed image scan failed; a fresh
canonical image gate must pass before signing or deployment, and the Fedora
repositories may move again before it.

## Two regions after the October 29 RPM refresh — 2026-10-29

The rebuilt runtime image in
[CI run 40845018289](https://github.com/swiftraccoon/simplestChat/actions/runs/40845018289)
(revision `8ceb61a62e9861058bb5e9703a3853ada473b409`) passed vulnerability and
license checks but failed on two new complete 62-byte `generic-api-key` regions
in `001/usr/lib/sysimage/rpm/rpmdb.sqlite`. Three previously reviewed RPM regions
recur. The [new evidence](secret-evidence/fedora-rpm-2026-10-29.json) supports only
the two newly added exact records. Owner `swiftraccoon` and expiry
**2026-11-29** remain unchanged; prior exact records retain their historical
contexts.

This review examines the canonical database directly. The opt-in Rust owner
encrypted only that retained file with OpenSSL CMS AES-256-GCM and RSA-OAEP with
SHA-256. The encrypted artifact's GitHub API length and digest were checked
before ZIP parsing. Its manifest joins the revision, run, public recipient,
ciphertext and decrypted database hashes. The private key stayed outside GitHub;
the temporary public-certificate variable was removed and its absence confirmed.
The complete regenerated ASCII projection equals the canonical scanner input,
and pinned fragment framing resolves each complete reported region uniquely by
coordinates, length and SHA-256. No local image rebuild or detector rerun is
claimed.

Both regions occupy `Basenames_key_idx` page 1824. Each contains 28 public
filename bytes and two serialized row-identifier bytes from a live index record,
then four decoded freeblock-header bytes and 28 surviving filename bytes from
a freed cell. The surviving bytes equal that live filename exactly. Live
row identifiers 26924 and 26942 join package 162, file indexes 126 and 144,
under `fedora-gpg-keys` **44-2/noarch**, matching the canonical package inventory.
Each filename and complete path independently agrees with live records in the
previously authenticated, rehashed immutable Fedora base database. That base
contains **44-1/noarch**; equal filename/path bytes do not imply equal package
versions. SQLite integrity checks passed for both databases, and page bounds,
cell/freeblock ownership and every covered byte were checked independently.
The interpretation follows SQLite's
[index representation](https://www.sqlite.org/fileformat.html#representation_of_sql_indices)
and [freeblock format](https://www.sqlite.org/fileformat.html#b_tree_pages), with
the public filenames owned by Fedora's
[RPM signing-key package](https://packages.fedoraproject.org/pkgs/fedora-repos/fedora-gpg-keys/).

No raw candidate, database or private-key bytes are published. These are exact
public-data classifications, with the complete metadata bytes included in each
match digest. A changed path, rule, format, region or additional finding remains
blocking. The observed image scan failed and CI contains required failures; a
fresh complete image gate and CI must pass before signing or deployment.

## Two regions after the vim 9.2.1202 refresh — 2026-10-19

When the runtime package layer was rebuilt from the Fedora 44 repositories
(`vim` 2:9.2.1129 became 2:9.2.1202-1.fc44), rpm rewrote its SQLite
`Basenames` index: two of the four reviewed regions recur byte-for-byte, two no
longer occur, and two new complete `generic-api-key` regions appeared at the
same path `001/usr/lib/sysimage/rpm/rpmdb.sqlite`, observed in
[CI run 39212373766](https://github.com/swiftraccoon/simplestChat/actions/runs/39212373766)
(revision `353c5e7755adb64e13251321cff77a098d0a6edb`, image
`sha256:eab407f8ef7ef96b03db3d8170463cce9b3d86c168f3abc08bbf9dda2ff7d2ed`,
artifact `12168437967` rehashed against GitHub's digest). The
[new evidence](secret-evidence/fedora-rpm-2026-10-19.json) covers the two new
regions; the two dormant fingerprints
(`image-match:0e1f4907…f648c`, `image-match:ae0325c1…0d999`) are removed from the
active ledger and the two recurring reviews keep their 2026-09-30 evidence.
Owner `swiftraccoon` and expiry **2026-11-29** are unchanged.

A new bounded local replay (two CPU cores, 2 GiB, 900-second deadline, the pinned
Fedora base and the canonical `dnf upgrade` plus `dnf install` transaction with
the same refresh epoch; no application built or executed) installed the same 148
runtime package identities as the canonical image. Its complete database and
projection differ from the canonical ones, as transaction timing shifts the
projection by 33 and 51 lines, but the pinned detector (gitleaks 8.30.1 on the
same ASCII projection) reports exactly four regions whose complete match bytes,
lengths and SHA-256 digests equal the canonical findings: the two recurring
reviews and the two new regions. Read-only `PRAGMA quick_check` passed.

The 58-byte region is one live `Basenames_key_idx` record for a public
`fedora-gpg-keys` 44-2 signing-key filename (26 filename bytes and two serialized
row-identifier bytes) followed by a 32-byte freeblock whose four-byte header and
surviving content are a freed copy of the same public filename; that filename is
also a live record in the authenticated immutable Fedora base database. The
detector's candidate is exactly the public filename. The 57-byte region spans two
live records of the same package (cell size, record header, two public filenames
and their row-identifier bytes), with the candidate being one filename plus one
row-identifier byte, exactly the structure of the three 57-byte regions reviewed
on 2026-09-30. Every detected byte is accounted for by index-cell structures or
freeblock metadata; no byte is an issued credential or a signing private key.

Each new ledger entry binds the exact rule, original layer path, pinned
scanner/projection format, complete match length and SHA-256. A changed region,
path, rule or format requires a fresh review; every additional finding remains
independently blocking. There is still no blanket path or package exception and
no automatic expiry renewal. A fresh canonical image gate is required before
signing or deployment, and the Fedora repositories may move again before it.

## Original review — 2026-09-30

Reviewed **2026-09-30** under the owner-authorized security rollout.
Owner: `swiftraccoon`. Review expiry: **2026-11-29**, unchanged.

The [current evidence](secret-evidence/fedora-rpm-2026-09-30-pr6.json) supports
four exact `generic-api-key` findings in
`001/usr/lib/sysimage/rpm/rpmdb.sqlite`. They contain public package filenames
and adjacent SQLite index metadata. This agent technical assessment approves
only those complete detected regions at that exact path; it neither exempts RPM
databases nor approves arbitrary package content.

## Canonical evidence and comparison

[CI run 36804977075](https://github.com/swiftraccoon/simplestChat/actions/runs/36804977075)
scanned revision `4839ebcc194e2a03b5653a720a6e9c39b64565ca`, image
`sha256:8694dee5fb069746c2e9618c2a324f54e53c2d3903158606aa3f37317faf51fe`.
Artifact `11137861810` was independently rehashed and all 18 members compared
before review; its ZIP SHA-256 is
`b4797374b470c1e22d3c7afc122c476d22f5038cd7daca75ba093dabeba140d8`.
Its four blocking secret findings are distinct from the prior reviewed spans.
The image gate failed; this review does not claim a subsequent passing build.

A new bounded local replay built only the canonical runtime package-install
instruction from the exact pinned Fedora base. It used two CPU cores, 2 GiB of
memory and a 900-second deadline; no application was built or executed. All 148
installed runtime package identities match the canonical SBOM, including the
updated `glibc` package. The separate authenticated static RPM input is outside
that installed inventory. Public signing-key filenames belong to the exact
`fedora-gpg-keys` version `44-2` package in the canonical SBOM.

The replay's entire 9,412,718-byte maintained ASCII projection equals the
canonical projection SHA-256
`c4fa9f2d789064aebe4a05c6d696b150196eceb855a9ae72b60808fc9cd465dd`.
All four complete scanner `Match` values also agree in length, SHA-256 and
coordinates: three 57-byte regions and one 65-byte region. This comparison uses
the complete detected bytes, not just the candidate token or a normalized SQL
value. The raw database hashes differ. The full canonical image archive was not
retained, so source-layout analysis is explicitly a replay observation, bound to
the canonical scanner bytes through the complete projection and span digests.

## Source assessment and limits

All four captured candidates occupy live `Basenames_key_idx` records. For three,
one printable serialized row-identifier byte directly follows a public filename.
Their complete 57-byte detected regions span two live filename/index records
apiece. The fourth candidate is exactly a public filename; its full 65-byte
region spans a live record and an adjacent 34-byte deleted-record freeblock.
The latter's four-byte freeblock header is accounted for, and its surviving
29-byte filename plus one-byte row identifier match a live record in the
independently authenticated immutable Fedora base database.

Read-only SQLite integrity checks, live row/package joins, explicit index-cell
and freeblock traversal, and canonical public filename hashes account for every
byte in all four regions. The interpretation follows SQLite's documented
[record format](https://www.sqlite.org/fileformat.html#record_format),
[index representation](https://www.sqlite.org/fileformat.html#representation_of_sql_indices)
and [B-tree freeblocks](https://www.sqlite.org/fileformat.html#b_tree_pages).
The filenames identify the public
[Fedora signing-key package](https://packages.fedoraproject.org/pkgs/fedora-repos/fedora-gpg-keys/);
they are not signing private keys or issued bearer tokens.

Each expiring ledger entry binds the exact rule, original layer path, pinned
scanner/projection format, complete match length and SHA-256. All serialized
row-identifier bytes remain included. A changed region, path, rule or format
requires a fresh review; every additional finding remains independently
blocking. There is no blanket path or package exception and no automatic expiry
renewal.

The [previous observation](secret-evidence/fedora-rpm-2026-09-30.json), from
run `36749727744`, remains historical evidence. Its four fingerprints are removed
from the active ledger and do not authorize either current or future findings.
Regression tests require each current review individually and reject superseded,
changed and additional spans.

Only hashes, coordinates and structural metadata are retained publicly. Candidate
values and raw scanner matches remain private. A fresh canonical image gate is
still required before signing or deployment.
