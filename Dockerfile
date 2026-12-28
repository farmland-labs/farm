# Build the `farm` CLI as a fully-static musl binary.
#
# Portable across Docker and Podman:
#   - No BuildKit-only features (no `# syntax=` directive, no
#     `RUN --mount=type=cache`, no `--output type=local`). The image
#     builds identically under `docker build`, `docker buildx build`,
#     and `podman build`.
#   - Multi-arch: the host's `--platform` flag (and QEMU emulation for
#     cross-arch) drive the target. `TARGETARCH` is honoured when
#     supplied (buildx supplies it automatically; under plain docker
#     build / podman build, pass `--build-arg TARGETARCH=amd64|arm64`).
#
# Build:
#   docker build --platform linux/amd64 --build-arg TARGETARCH=amd64 -t farm-builder farm/
#   podman build --platform linux/amd64 --build-arg TARGETARCH=amd64 -t farm-builder farm/
#
# Extract the binary (works the same on both runtimes):
#   id=$(docker create farm-builder) && docker cp "$id:/farm" ./dist/farm && docker rm "$id"
#   id=$(podman create farm-builder) && podman cp "$id:/farm" ./dist/farm && podman rm "$id"
#
# The `Farmfile` in this directory wraps the common cases as
# `linux-amd64-{docker,podman}` / `linux-arm64-{docker,podman}` operations.

# ---- Build stage ---------------------------------------------------------
# Pin the Rust toolchain by minor version. Bump when you bump the
# `edition` / MSRV in Cargo.toml.
FROM rust:1.97.1-alpine AS builder

# TARGETARCH is supplied automatically by `docker buildx`. Under plain
# `docker build` or `podman build` pass `--build-arg TARGETARCH=amd64|arm64`.
# Defaults to amd64 when unset so a bare `docker build` still works.
ARG TARGETARCH=amd64

# musl-dev is the musl libc headers (blake3 compiles C/assembly). farm
# has no TLS or OpenSSL dependency. git is needed because cargo resolves
# git deps at fetch time.
RUN apk add --no-cache \
    musl-dev \
    git \
    bash

# Map Docker's TARGETARCH (amd64|arm64) to Rust target triples and
# install the matching musl target. Cross-arch builds work via QEMU.
RUN case "${TARGETARCH}" in \
        amd64) echo x86_64-unknown-linux-musl  > /tmp/rust-target ;; \
        arm64) echo aarch64-unknown-linux-musl > /tmp/rust-target ;; \
        *)     echo "Unsupported TARGETARCH=${TARGETARCH}" >&2; exit 1 ;; \
    esac && rustup target add "$(cat /tmp/rust-target)"

WORKDIR /src

# Dependencies first, in their own layer: built against stub sources from
# the manifest and lockfile only, so a source change reuses this layer
# instead of recompiling every dependency. `--locked`: the lockfile must
# match Cargo.toml; a stale one fails here instead of being re-resolved
# silently. No `--mount=type=cache` here — that's a BuildKit-only feature
# and would break podman + classic docker.
COPY Cargo.toml Cargo.lock build.rs ./
RUN mkdir -p src/bin/farm benches && \
    echo > src/lib.rs && \
    echo 'fn main() {}' > src/bin/farm/main.rs && \
    echo 'fn main() {}' > benches/cache_bench.rs && \
    cargo build --release --locked --target "$(cat /tmp/rust-target)" --bin farm && \
    rm -rf src benches

# farm/ is fully self-contained.
COPY . .

# Build. Drop what the stub build left of farm itself (its fingerprints
# would look fresh to cargo) and build the real sources.
RUN TARGET="$(cat /tmp/rust-target)" && \
    rm -rf target/${TARGET}/release/.fingerprint/farm-* target/${TARGET}/release/build/farm-* \
           target/${TARGET}/release/deps/farm-* target/${TARGET}/release/deps/libfarm-* && \
    cargo build --release --locked --target "$TARGET" --bin farm && \
    cp "target/${TARGET}/release/farm" /farm && \
    strip /farm 2>/dev/null || true

# ---- Final stage ---------------------------------------------------------
# Plain `scratch` image carrying only the static binary at `/farm`.
# Extract it with `{docker,podman} create <image>` + `cp`. (We avoid
# `--output type=local` because it's BuildKit-only.)
FROM scratch
COPY --from=builder /farm /farm
