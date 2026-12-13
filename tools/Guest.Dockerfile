# Build with Docker BuildKit and export only the two runtime files.
FROM ubuntu:24.04 AS builder
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
    build-essential gcc-aarch64-linux-gnu libc6-dev-arm64-cross gawk gettext \
    libncurses-dev zlib1g-dev file rsync unzip wget python3 zstd cpio fakeroot \
    curl ca-certificates gpgv git bzip2 xz-utils patch time diffutils perl \
    && mkdir /build && chown ubuntu:ubuntu /build
WORKDIR /build
COPY --chown=ubuntu:ubuntu guest/ guest/
COPY --chown=ubuntu:ubuntu assets/openwrt.gpg assets/
COPY --chown=ubuntu:ubuntu tools/build-guest.sh tools/pack.sh tools/
USER ubuntu
RUN bash tools/build-guest.sh

FROM scratch
COPY --from=builder /build/runtime/arm.kernel /build/runtime/guest.cpio /
