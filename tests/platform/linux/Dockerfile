FROM rust:1.85-bookworm

RUN apt-get update \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        build-essential \
        ca-certificates \
        clang \
        libclang-dev \
        libssl-dev \
        libxml2-dev \
        pkg-config \
        zlib1g-dev \
    && rustup component add clippy rustfmt \
    && rm -rf /var/lib/apt/lists/*

ENV CARGO_TARGET_DIR=/tmp/anyconnect-target
WORKDIR /work

COPY tests/platform/linux/run.sh /usr/local/bin/verify-anyconnect-linux
ENTRYPOINT ["/usr/local/bin/verify-anyconnect-linux"]
