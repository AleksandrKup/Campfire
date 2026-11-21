ARG RUST_VERSION=1.99.0
ARG RELEASE_BASE=debian:trixie
FROM rust:${RUST_VERSION}-trixie AS toolchain
RUN rustup component add clippy rustfmt

FROM ${RELEASE_BASE}
ARG RUST_VERSION
ARG RELEASE_PLATFORM
COPY --from=toolchain /usr/local/rustup/toolchains/${RUST_VERSION}-x86_64-unknown-linux-gnu /opt/rust
COPY --from=toolchain /etc/ssl/certs/ca-certificates.crt /tmp/campfire-build-ca.pem
COPY install-dependencies.sh /tmp/install-campfire-dependencies.sh
RUN /bin/bash /tmp/install-campfire-dependencies.sh "$RELEASE_PLATFORM" \
    && rm /tmp/install-campfire-dependencies.sh /tmp/campfire-build-ca.pem
ENV PATH=/opt/rust/bin:$PATH \
    CAMPFIRE_RELEASE_PLATFORM=${RELEASE_PLATFORM} \
    CARGO_HOME=/build/cargo \
    CARGO_TARGET_DIR=/build/target \
    CARGO_INCREMENTAL=0 \
    GIT_OPTIONAL_LOCKS=0
RUN rustc --version && git config --system --add safe.directory /source
WORKDIR /source
