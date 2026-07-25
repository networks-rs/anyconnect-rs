#!/bin/sh
set -eu

root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
platforms=${ANYCONNECT_DOCKER_PLATFORMS:-"linux/amd64 linux/arm64"}

for platform in $platforms; do
    arch=${platform#linux/}
    image="anyconnect-rs-linux-${arch}:rust-1.85"
    echo "building verification image for $platform"
    docker build \
        --platform "$platform" \
        --file "$root/tests/platform/linux/Dockerfile" \
        --tag "$image" \
        "$root"
    echo "running source, static, shared, and safe-API checks for $platform"
    docker run --rm \
        --platform "$platform" \
        --volume "$root:/work:ro" \
        "$image"
done
