# Official multi-architecture image digests verified 2026-09-09. The package
# refresh epoch also advances for security updates between base-digest reviews.
ARG FEDORA_REFRESH_EPOCH=2026-11-15

# Node builds the frontend and projects image reviews; it is never deployed.
# Pin the latest stable Current release and its verified multi-arch manifest.
FROM docker.io/library/node:26.10.0-bookworm-slim@sha256:662933cf47f013bc8e4beb31a6116448427a82057ba7c42c97e4c5ba766504c2 AS image-review-inputs
COPY security/exceptions.json /reviews.json
# Only image-relevant reviews invalidate package layers. The complete current
# policy is still validated by the independent image audit on every release.
RUN node --input-type=module - /reviews.json /image-exceptions.json <<'IMAGE_REVIEWS'
import { readFileSync, writeFileSync } from 'node:fs';
const [input, output] = process.argv.slice(2);
const policy = JSON.parse(readFileSync(input, 'utf8'));
if (policy.schemaVersion !== 1 || !Array.isArray(policy.exceptions) ||
    !policy.exceptions.every(row => row && typeof row === 'object' &&
      !Array.isArray(row) && typeof row.scanner === 'string')) {
  throw new Error('Invalid image review input');
}
const scanners = new Set(['grype', 'image-license', 'gitleaks']);
const records = policy.exceptions.filter(row => scanners.has(row.scanner))
  .map(row => JSON.stringify(Object.fromEntries(Object.keys(row).sort().map(key => [key, row[key]]))))
  .sort().map(row => JSON.parse(row));
writeFileSync(output, JSON.stringify({ schemaVersion: 1, exceptions: records }) + '\n', { mode: 0o644 });
IMAGE_REVIEWS

FROM docker.io/library/node:26.10.0-bookworm-slim@sha256:662933cf47f013bc8e4beb31a6116448427a82057ba7c42c97e4c5ba766504c2 AS web-builder
COPY build/install-npm.mjs /usr/local/lib/install-simplestchat-npm.mjs
RUN node /usr/local/lib/install-simplestchat-npm.mjs /opt/npm-12.2.0
ENV PATH="/opt/npm-12.2.0/bin:${PATH}"
WORKDIR /web
COPY web/package.json web/package-lock.json ./
RUN npm ci --ignore-scripts
COPY web/tsconfig.json web/tsconfig.app.json web/tsconfig.tools.json web/vite.config.ts web/index.html web/bundle-budget.json ./
COPY web/scripts/check-bundle.mjs web/scripts/mediasoup-runtime.mjs ./scripts/
COPY web/public ./public
COPY web/src ./src
ARG SOURCE_REVISION=unknown
ENV SOURCE_REVISION=${SOURCE_REVISION}
RUN npm run build

# Build on the same supported Fedora release used at runtime. mediasoup-sys
# requires a C++ toolchain and the static C/C++ runtime libraries.
FROM docker.io/library/fedora:44@sha256:43b29f65a41eb9c35e1cd5323e3bdf3b655c2357a9f4f1ff2f9c2798e5045d80 AS builder
ARG FEDORA_REFRESH_EPOCH
# Relevant public reviews invalidate package caches without entering image layers.
RUN --mount=type=bind,from=image-review-inputs,source=/image-exceptions.json,target=/tmp/simplestchat-image-exceptions.json,readonly \
    --mount=type=bind,source=security/image-policy.json,target=/tmp/simplestchat-image-policy.json,readonly \
    test -n "${FEDORA_REFRESH_EPOCH}" \
    && test -s /tmp/simplestchat-image-exceptions.json \
    && test -s /tmp/simplestchat-image-policy.json \
    && dnf upgrade -y --refresh \
    && dnf install -y --setopt=install_weak_deps=False \
    ca-certificates \
    cmake \
    clang-devel \
    curl \
    gcc \
    gcc-c++ \
    git \
    glibc-static \
    golang \
    gzip \
    libstdc++-static \
    make \
    meson \
    ninja-build \
    perl \
    pkgconf-pkg-config \
    python3 \
    python3-devel \
    python3-pip \
    tar \
    which \
    && dnf clean all

# Fedora 44 currently has no native OpenSSL static-devel package. Build the
# current stable release from its official, checksum-pinned source so both the C++
# worker and Rust OpenSSL bindings use one version and the runtime cannot load
# an older libssl with the same SONAME.
COPY build/install-openssl.sh /usr/local/bin/install-simplestchat-openssl
RUN /usr/local/bin/install-simplestchat-openssl /opt/openssl-4.1.1
ENV OPENSSL_DIR=/opt/openssl-4.1.1 \
    OPENSSL_STATIC=1 \
    PKG_CONFIG_PATH=/opt/openssl-4.1.1/lib/pkgconfig

# Verify rustup before executing it. TARGETARCH is supplied by Docker/BuildKit;
# the uname fallback also supports direct Podman builds.
ARG TARGETARCH
RUN set -eu; \
    build_arch="${TARGETARCH:-$(uname -m)}"; \
    case "${build_arch}" in \
        amd64|x86_64) \
            rust_arch="x86_64-unknown-linux-gnu"; \
            rustup_sha256="dda7234360b7f578ca8b0ddcb80145646fa61a67c1720a5abc7051b35c9fcb71" \
            ;; \
        arm64|aarch64) \
            rust_arch="aarch64-unknown-linux-gnu"; \
            rustup_sha256="15f6e4ce9f583b929c996c91562bad6d4454f3281de858b02cdfdef615fac433" \
            ;; \
        *) echo "unsupported build architecture: ${build_arch}" >&2; exit 1 ;; \
    esac; \
    curl --fail --show-error --location --proto '=https' --tlsv1.2 \
        "https://static.rust-lang.org/rustup/archive/1.29.1/${rust_arch}/rustup-init" \
        --output /tmp/rustup-init; \
    echo "${rustup_sha256}  /tmp/rustup-init" | sha256sum --check --strict; \
    chmod +x /tmp/rustup-init; \
    /tmp/rustup-init -y --default-toolchain 1.99.0 --profile minimal \
        --component rustfmt; \
    rm /tmp/rustup-init
ENV PATH="/root/.cargo/bin:${PATH}"

# The current Rust wrapper supports an authenticated external AWS-LC release.
# Use distinct symbols and an archive name so it can coexist with OpenSSL.
COPY build/install-aws-lc.sh /usr/local/bin/install-simplestchat-aws-lc
RUN /usr/local/bin/install-simplestchat-aws-lc /opt/aws-lc-5.11.0
ENV AWS_LC_SYS_SYSTEM_DIR=/opt/aws-lc-5.11.0 \
    AWS_LC_SYS_STATIC=1 \
    AWS_LC_SYS_SYSTEM_SKIP_VERSION_CHECK=0

WORKDIR /app
# The toolchain and build-required rustfmt component are installed above. Do not
# copy the developer toolchain file: its IDE-only components would enter this layer.
COPY build/pip-constraints.txt /opt/simplestchat/pip-constraints.txt
ENV PIP_CONSTRAINT=/opt/simplestchat/pip-constraints.txt
COPY Cargo.toml Cargo.lock ./
COPY load_tests/Cargo.toml load_tests/Cargo.toml
COPY xtask/Cargo.toml xtask/Cargo.toml
COPY crates/toolkit/Cargo.toml crates/toolkit/Cargo.toml
COPY crates/ci/Cargo.toml crates/ci/Cargo.toml
COPY crates/release/Cargo.toml crates/release/Cargo.toml
COPY crates/lobby-seed/Cargo.toml crates/lobby-seed/Cargo.toml
COPY crates/security/Cargo.toml crates/security/Cargo.toml
COPY ops/Cargo.toml ops/Cargo.toml
COPY vendor ./vendor

# Cargo loads every workspace manifest, so each member gets a stub target. The
# stubs stay in place; the load-test stage copies the real sources over them.
RUN mkdir -p src load_tests/src xtask/src crates/toolkit/src crates/ci/src crates/release/src crates/lobby-seed/src crates/security/src ops/src \
    && printf '#![allow(non_snake_case)]\nfn main() {}\n' > src/main.rs \
    && printf '#![allow(non_snake_case)]\n' > src/lib.rs \
    && printf 'fn main() {}\n' > load_tests/src/main.rs \
    && printf '' > load_tests/src/lib.rs \
    && printf 'fn main() {}\n' > xtask/src/main.rs \
    && printf '' > crates/toolkit/src/lib.rs \
    && printf 'fn main() {}\n' > crates/ci/src/main.rs \
    && printf '' > crates/ci/src/lib.rs \
    && printf 'fn main() {}\n' > crates/release/src/main.rs \
    && printf '' > crates/lobby-seed/src/lib.rs \
    && printf 'fn main() {}\n' > crates/security/src/main.rs \
    && printf '' > crates/security/src/lib.rs \
    && printf 'fn main() {}\n' > ops/src/main.rs \
    && printf '' > ops/src/lib.rs
# The security crate is built here from its real sources and the locked
# registry dependencies alone: it compiles no vendored crate, so it can
# authenticate the vendored sources before anything that does. It then
# authenticates the exact cargo-auditable executable before either application
# build: its dependency section must survive in the final executable for image
# auditing. It downloads with this stage's curl and admits only the archive the
# tool lock names. Its checks of a saved image need the ops crate, whose sources
# are still stubs here, and are left out.
COPY build/security-tools.lock.json ./build/
COPY crates/security/src ./crates/security/src
RUN cargo build --locked --release -p simplestchat-security --no-default-features --bin simplestchat-security \
    && target/release/simplestchat-security vendor verify --cache /tmp/vendor-cache --output /app/vendor-evidence \
    && target/release/simplestchat-security tools install --tools cargo-auditable --directory /opt/security-tools
# Warm every dependency, including the native worker, against stub sources.
# This layer is reused until the manifest, lockfile or vendored patches change,
# so a source-only build compiles this crate alone instead of the whole graph.
RUN /opt/security-tools/bin/cargo-auditable auditable build --locked --release --bin simplestChat \
    && rm -rf src \
        target/release/simplestChat \
        target/release/deps/simplestChat-* target/release/deps/libsimplestchat-* \
        target/release/.fingerprint/simplestChat-* target/release/.fingerprint/simplestchat-*
COPY src ./src
# After the dependency layer, so a build-script change rebuilds only this crate.
COPY build.rs ./
# Keep the workspace member real in build-only layers; no ops binary is built
# or copied into the production runtime image.
COPY ops/src ./ops/src
COPY ops/ops-build-inputs.lock.json ./ops/ops-build-inputs.lock.json
COPY migrations/*.sql ./migrations/
RUN target/release/simplestchat-security tools path cargo-auditable --directory /opt/security-tools \
    && /opt/security-tools/bin/cargo-auditable auditable build --locked --release --bin simplestChat \
        --message-format=json > /app/cargo-build.json \
    && strings target/release/simplestChat | grep -Fq 'OpenSSL 4.1.1 1 Dec 2026' \
    && ! strings target/release/simplestChat | grep -Fq 'OpenSSL 3.0.8' \
    && ! ldd target/release/simplestChat | grep -Eq 'lib(ssl|crypto)\.so'
COPY build/install-openssl.sh build/install-aws-lc.sh ./build/
RUN target/release/simplestchat-security native --root /app \
    --vendor-report /app/vendor-evidence/report.json \
    --cargo-messages /app/cargo-build.json --cargo-home /root/.cargo \
    --openssl-prefix /opt/openssl-4.1.1 --aws-lc-prefix /opt/aws-lc-5.11.0 \
    --output /app/native-components.build.json
# The licence comes from the receipted source archive that the native check
# above authenticated, byte for byte.
RUN mkdir /app/native-licenses \
    && tar -xzOf /opt/aws-lc-5.11.0/share/simplestchat/aws-lc-source.tar.gz aws-lc-5.11.0/LICENSE \
        > /app/native-licenses/aws-lc.LICENSE

# The load tester has a separate target so its WebRTC client dependencies and
# executable are absent from the default production image.
FROM builder AS loadtest-builder
COPY load_tests ./load_tests
RUN cargo build --locked --release -p simplestchat-load-test --bin load_test

FROM docker.io/library/fedora:44@sha256:43b29f65a41eb9c35e1cd5323e3bdf3b655c2357a9f4f1ff2f9c2798e5045d80 AS runtime-base
ARG FEDORA_REFRESH_EPOCH
# Keep the inherited notice visible for Vim bytes in the published Fedora base layer.
RUN --mount=type=bind,from=image-review-inputs,source=/image-exceptions.json,target=/tmp/simplestchat-image-exceptions.json,readonly \
    --mount=type=bind,source=security/image-policy.json,target=/tmp/simplestchat-image-policy.json,readonly \
    test -n "${FEDORA_REFRESH_EPOCH}" \
    && test -s /tmp/simplestchat-image-exceptions.json \
    && test -s /tmp/simplestchat-image-policy.json \
    && install -D -m 0644 /usr/share/licenses/vim-data/LICENSE /usr/share/licenses/simplestchat/fedora-base-vim/LICENSE \
    && dnf remove -y --setopt=clean_requirements_on_remove=False vim-minimal vim-data \
    && dnf upgrade -y --refresh \
    && dnf install -y --setopt=install_weak_deps=False \
    ca-certificates \
    libstdc++ \
    openssl-libs \
    shadow-utils \
    && ! rpm -q --quiet vim-minimal \
    && ! rpm -q --quiet vim-data \
    && echo '0b3f1f330cb1b179bb17c7c687d4cec601e0aa3462bc7f890ad4c3888d37d720  /usr/share/licenses/simplestchat/fedora-base-vim/LICENSE' | sha256sum --check --status \
    && groupadd --gid 10001 simplestchat \
    && useradd --system --uid 10001 --gid 10001 --home-dir /nonexistent \
        --shell /sbin/nologin simplestchat \
    && dnf clean all \
    && rm -f /etc/ld.so.cache /etc/nsswitch.conf
# Keep runtime name lookup within glibc's built-in files/DNS implementations.
# Replace the base image's authselect symlink before COPY can follow it.
# The image audit verifies these bytes and default-directory library resolution.
COPY security/runtime/nsswitch.conf /etc/nsswitch.conf

WORKDIR /app
ARG SOURCE_REVISION=unknown
ENV SOURCE_REVISION=${SOURCE_REVISION}
COPY --from=builder /app/target/release/simplestChat /app/simplestChat
COPY --from=builder /app/native-components.build.json /usr/share/simplestchat/native-components.json
COPY --from=builder /app/migrations /app/migrations
COPY --from=builder /app/vendor/seclists-passwords/LICENSE /app/vendor/seclists-passwords/README.md /usr/share/licenses/simplestchat/seclists/
COPY --from=builder /app/native-licenses/aws-lc.LICENSE /usr/share/licenses/simplestchat/aws-lc/LICENSE
COPY --from=web-builder /web/dist /app/web/dist
RUN ldd /app/simplestChat > /tmp/simplestchat-ldd \
    && ! grep -Fq 'not found' /tmp/simplestchat-ldd \
    && rm /tmp/simplestchat-ldd

USER 10001:10001
EXPOSE 3000
ENV RUST_LOG=simplestchat=info,mediasoup=warn
CMD ["/app/simplestChat"]

FROM runtime-base AS loadtest
COPY --from=loadtest-builder --chown=10001:10001 /app/target/release/load_test /app/load_test
USER root
RUN ldd /app/load_test > /tmp/load-test-ldd \
    && ! grep -Fq 'not found' /tmp/load-test-ldd \
    && rm /tmp/load-test-ldd \
    && mkdir /results \
    && chown 10001:10001 /results
USER 10001:10001
WORKDIR /results
ENTRYPOINT ["/app/load_test"]
CMD ["--help"]

# Keep this final so an unqualified build produces the least-privileged server
# image, not the load-testing image.
FROM runtime-base AS production
