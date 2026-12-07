# anyconnect-rs

Safe, source-built Rust bindings for the VPN protocols implemented by
[OpenConnect](https://www.infradead.org/openconnect/), with Cisco
AnyConnect/ocserv selected by default.

The project targets service and library integrations rather than providing a
VPN user interface. It exposes authentication forms, connection lifecycle,
TUN/socket integration, mobile metadata, DNS control, secondary
authentication, and runtime protocol/capability discovery.

No Cisco proprietary source is included. The native implementation is the
official LGPL-2.1-only OpenConnect 9.20 source.

## Workspace layout

| Crate            | Purpose                                                                                                  |
| ---------------- | -------------------------------------------------------------------------------------------------------- |
| `anyconnect-sys` | Generates FFI declarations from the pinned `openconnect.h` and compiles the matching OpenConnect source. |
| `anyconnect`     | Owns native state, contains callback panics at the FFI boundary, and exposes Rust-owned safe types.      |

The native and safe layers are built from one source revision, preventing a
generated-binding/native-library version mismatch.

### Rust and native dependency boundaries

- Rust 1.85 is the minimum supported Rust version.
- DNS can be supplied through the `DnsResolver` trait. The default `rust-dns`
  feature provides a Hickory DNS backend.
- The safe crate does not depend on the high-level `openssl` crate.
- OpenConnect 9.20 still implements its TLS and DTLS transports against the
  OpenSSL C ABI, so `openssl-sys` remains an intentional dependency of
  `anyconnect-sys`.
- TLS integration tests use Rustls and generate their certificates with
  `rcgen`.

Replacing the native OpenSSL boundary with Rustls would require a new
OpenConnect transport implementation; it is not a dependency substitution.

## Supported VPN protocols

The pinned source exposes these public protocol backends:

| Name passed to `ClientBuilder::protocol` | Compatible service                  |
| ---------------------------------------- | ----------------------------------- |
| `anyconnect`                             | Cisco AnyConnect SSL VPN and ocserv |
| `nc`                                     | Juniper Network Connect             |
| `gp`                                     | Palo Alto Networks GlobalProtect    |
| `pulse`                                  | Pulse Connect Secure                |
| `f5`                                     | F5 BIG-IP SSL VPN                   |
| `fortinet`                               | FortiGate SSL VPN                   |
| `array`                                  | Array Networks SSL VPN              |

Use `supported_protocols()` instead of hard-coding this list when presenting
runtime choices:

```text
cargo run -p anyconnect --example protocols
```

The safe API and source build cover every backend above. The local TLS E2E
suite concentrates on the AnyConnect authentication protocol; interoperability
with a particular vendor appliance still needs validation against that
appliance and firmware version.

## Quick start

Add the safe crate:

```toml
[dependencies]
anyconnect = "0.1"
```

Install native build requirements:

```text
# Debian/Ubuntu
apt install build-essential pkg-config libxml2-dev zlib1g-dev libssl-dev

# macOS
brew install pkgconf openssl@3
```

Create and authenticate a client:

```rust,no_run
use anyconnect::{AuthFormResult, Client, FormOptionKind};

let username = "alice".to_owned();
let password = "secret".to_owned();
let mut client = Client::builder()
    .url("https://vpn.example.com")
    .authentication_handler(move |form| {
        for mut option in form.options() {
            match (option.name().as_deref(), option.kind()) {
                (Some("username"), FormOptionKind::Text) => {
                    option.set_value(&username).unwrap();
                }
                (Some("password"), FormOptionKind::Password) => {
                    option.set_value(&password).unwrap();
                }
                _ => {}
            }
        }
        AuthFormResult::Submit
    })
    // The default certificate callback rejects validation failures.
    // A production override should use normal trust validation or pinning.
    .build()?;

client.obtain_cookie()?;
client.make_cstp_connection()?;
let network = client.network_config()?;
println!("assigned address: {:?}", network.address);

# Ok::<(), anyconnect::Error>(())
```

OpenConnect's connection loop is blocking. Move `Client` to a dedicated thread
and use `CommandHandle` to send cancel, pause, detach, or statistics commands.

## Build configuration

### Cargo features

| Feature            | Default | Effect                                                                                                                                                                                      |
| ------------------ | ------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `static`           | Yes     | Builds and links OpenConnect statically.                                                                                                                                                    |
| `rust-dns`         | Yes     | Exposes the Hickory-based `HickoryDnsResolver` on Unix targets.                                                                                                                             |
| `vendored-openssl` | No      | Builds OpenSSL through `openssl-src` instead of discovering a system installation.                                                                                                          |
| `rediect-tun-dns`  | No      | Redirects DNS packets already routed into a caller-owned TUN to the first headend DNS server and restores the response source address. Intended for OpenHarmony compatibility environments. |
| `vendored-libxml2` | No      | Forces bundled static libxml2 on OpenHarmony; OHOS also uses it automatically when no external prefix is configured. |

Common build modes:

```text
# Static OpenConnect, system OpenSSL, Rust DNS
cargo build

# Static OpenConnect and source-built OpenSSL
cargo build --features vendored-openssl

# OpenHarmony with bundled TLS/XML dependencies and TUN DNS forwarding
cargo build --features vendored-openssl,vendored-libxml2,rediect-tun-dns

# Shared OpenConnect while retaining Rust DNS
cargo build --no-default-features --features rust-dns
```

Disabling all default features also disables `rust-dns`. Application-provided
`DnsResolver` closures remain part of the safe Unix API and do not require the
Hickory feature.

### Source and dependency discovery

The pinned OpenConnect tree is stored at
`crates/anyconnect-sys/vendor/openconnect`. Generated Autoconf release files
that are absent from the upstream Git tag are stored separately in
`crates/anyconnect-sys/build-aux/openconnect-9.20`. The build combines both
inputs under `OUT_DIR`; it does not modify the checked-in source.

The source is pinned to OpenConnect 9.20 commit
`8ae87c089bac597d9e09902bbedd03e0c45d8269`; provenance and release checksums
are recorded in `crates/anyconnect-sys/SOURCE.md`.

Cargo packages produced by this workspace contain both source inputs, so
consumers do not need Git, Autoconf, Automake, or Libtool.

The source build requires a C compiler, POSIX shell, `make`, `pkg-config`,
zlib, and OpenSSL. Desktop and other mobile targets discover libxml2 from the
build environment. OpenHarmony uses the bundled libxml2 2.15.3 source when no
explicit prefix is provided, without network access or CMake. Discovery can be
overridden with:

| Variable                   | Purpose                                            |
| -------------------------- | -------------------------------------------------- |
| `ANYCONNECT_LIBXML2_DIR`   | libxml2 prefix                                     |
| `ANYCONNECT_ZLIB_DIR`      | zlib prefix                                        |
| `ANYCONNECT_OPENSSL_DIR`   | OpenSSL prefix                                     |
| `ANYCONNECT_SOURCE_DIR`    | compatible OpenConnect source tree                 |
| `ANYCONNECT_LIB_DIR`       | already-built OpenConnect library directory        |
| `ANYCONNECT_SYS_NO_LINK=1` | generate and check bindings without native linking |

Dependency-prefix variables also accept Cargo's target-prefixed form, for
example `AARCH64_UNKNOWN_LINUX_GNU_ANYCONNECT_LIBXML2_DIR`.

## Supported targets

The source-build matrix follows the platform and architecture coverage used by
the local `cronet-rs` workspace:

| Platform    | Architectures                            | Rust targets                                                                                     |
| ----------- | ---------------------------------------- | ------------------------------------------------------------------------------------------------ |
| Linux       | x86-64, ARM64                            | `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu`                                          |
| macOS       | x86-64, Apple Silicon                    | `x86_64-apple-darwin`, `aarch64-apple-darwin`                                                    |
| Android     | x86, x86-64, ARMv7, ARM64                | `i686-linux-android`, `x86_64-linux-android`, `armv7-linux-androideabi`, `aarch64-linux-android` |
| iOS         | x86-64 Simulator, ARM64 Simulator/device | `x86_64-apple-ios`, `aarch64-apple-ios-sim`, `aarch64-apple-ios`                                 |
| Windows     | x86-64, ARM64                            | `x86_64-pc-windows-gnu`, `aarch64-pc-windows-gnullvm`                                            |
| OpenHarmony | ARMv7, ARM64, x86-64                     | `armv7-unknown-linux-ohos`, `aarch64-unknown-linux-ohos`, `x86_64-unknown-linux-ohos`            |

OpenConnect's Windows build uses Autoconf and MinGW, not MSVC. Windows support
therefore uses Rust's GNU/gnullvm targets.

## Mobile integration

The safe API exposes the non-UI controls required by Android, iOS, and
OpenHarmony VPN services:

- caller-owned TUN descriptors, TUN setup callbacks, and transport reconnect
  (`reconnecting_handler` / `reconnected_handler`) callbacks;
- socket protection callbacks;
- Rust or platform-provided DNS;
- requested MTU, DPD, PFS, TOS propagation, IPv6/DTLS controls, and connection
  reset;
- platform version, device type/identifier, exact User-Agent, client version,
  SNI, hostname, local name, and URL-path overrides;
- authentication expiry, idle timeout, interface name, compression, and
  traffic statistics;
- copied peer-certificate details, certificate DER, and certificate-chain DER;
- XML profile hash caching, XML POST compatibility, log level, and certificate
  expiry warning controls.

OpenHarmony clients can pass `OpenHarmony` to `Client::set_reported_os`; the
vendored OpenConnect source accepts it and emits that value as the AnyConnect
device identifier instead of rejecting it as an unknown platform.

### DNS

For mobile services, prefer DNS servers supplied by the active network:

```rust,no_run
use std::net::{IpAddr, Ipv4Addr};

use anyconnect::{Client, HickoryDnsResolver};

let resolver = HickoryDnsResolver::from_nameservers(
    &[IpAddr::V4(Ipv4Addr::new(192, 0, 2, 53))],
    53,
)?;
let client = Client::builder()
    .url("https://vpn.corp.example")
    .dns_resolver_backend(resolver)
    .build()?;

# Ok::<(), Box<dyn std::error::Error>>(())
```

Hickory performs DNS protocol handling and caching in Rust. NXDOMAIN/NODATA
returns `DnsResolution::NotFound`; transport and server failures return
`DnsResolution::Failed`. It never silently falls back to the system resolver.

System fallback is available only when an application resolver explicitly
returns `DnsResolution::System`:

```rust,no_run
use std::net::{IpAddr, Ipv4Addr};

use anyconnect::{Client, DnsResolution};

let client = Client::builder()
    .dns_resolver(|hostname| {
        if hostname == "vpn.corp.example" {
            DnsResolution::Addresses(vec![IpAddr::V4(Ipv4Addr::new(10, 0, 0, 10))])
        } else {
            DnsResolution::System
        }
    })
    .build()?;

# Ok::<(), anyconnect::Error>(())
```

When resolver sockets must be associated with or excluded from a specific
mobile network, implement `DnsResolver` using the platform networking API.

## Authentication and secondary authentication

Authentication is driven by `AuthForm` callbacks. The safe form types expose:

- group selection and refreshed forms;
- ignored/active secondary-authentication fields;
- fixed and editable secondary usernames;
- password, OTP, next-token, PIN, and password-change challenges;
- certificate and multiple-certificate authentication metadata.

Multiple-certificate authentication is configured with
`set_secondary_client_certificate()` and, for encrypted keys,
`set_secondary_key_password()`.

Built-in OATH supports TOTP and HOTP. HOTP state can be persisted through
token lock/unlock callbacks:

```rust,no_run
use anyconnect::{Client, TokenLockResult, TokenMode};

let mut client = Client::builder()
    .token_storage_handlers(
        || TokenLockResult::Unchanged,
        |updated_secret| {
            // Persist the updated HOTP counter, then release the lock.
            let _ = updated_secret;
            true
        },
    )
    .build()?;

client.set_token_mode(
    TokenMode::Hotp,
    Some("base32:GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ,0"),
)?;

# Ok::<(), anyconnect::Error>(())
```

`TokenMode` also models SecurID, YubiOATH, and OIDC. Use
`build_capabilities()` before selecting an optional native backend.

CSD wrapper configuration and environment APIs are exposed, but wrapper
discovery, HostScan policy, embedded WebView, and user-interface orchestration
remain application responsibilities.

## Verification

Run the workspace checks:

```text
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo test --workspace --all-features --locked
```

Platform verification entry points:

```text
./scripts/verify-docker-linux.sh
./scripts/verify-android.sh
./scripts/verify-ios.sh
./scripts/verify-windows.sh
./scripts/verify-ohos.sh
./scripts/verify-ohos-qemu.sh
```

- Linux runs under Rust 1.85 Docker containers for amd64 and arm64.
- Android builds static and dynamic packages for all four ABIs.
- iOS builds device and simulator targets in both linkage modes and runs the
  ARM64 Simulator harness.
- Windows builds GNU/gnullvm x86-64 and ARM64 artifacts and runs the smoke
  programs in architecture-matched Wine containers. Set
  `ANYCONNECT_WINDOWS_SKIP_DOCKER=1` for build/PE auditing only.

The Rustls E2E suite covers group policies, password challenge variants, TOTP,
deterministic HOTP with counter persistence, and secondary client
certificates:

```text
cargo test -p anyconnect --test second_auth_e2e
```

### OpenHarmony / OHOS

Build and audit all three Native SDK targets:

```text
export OHOS_SDK_NATIVE=/path/to/sdk/default/openharmony/native
./scripts/verify-ohos.sh
```

The script builds bundled static libxml2 and vendored OpenSSL, then compiles
OpenConnect and the safe runner. It performs no separate libxml2 download.
OpenConnect, OpenSSL, and libxml2 are included in the resulting native
artifact. zlib is deliberately supplied by the operating system: the final
OHOS shared object has `DT_NEEDED: libz.so`.

Run the HAP harness on a connected device or emulator:

```text
export HVIGORW=/path/to/DevEco-Studio/Contents/tools/hvigor/bin/hvigorw
export NODE_HOME=/path/to/DevEco-Studio/Contents/tools/node
./tests/ohos-e2e/run.sh
```

`OHOS_E2E_TARGET` selects the HAP ABI and defaults to AArch64. The HAP does not
bundle `libz.so`, so a `PASS` also verifies access to the system library.

For full-system QEMU validation, provide the `armv7a_virt`, `arm64_virt`, and
`x86_64_virt` OpenHarmony packages:

```text
export OHOS_QEMU_PACKAGES_DIR=/path/to/qemu/packages
./scripts/verify-ohos-qemu.sh
```

QEMU boots every architecture in snapshot mode and runs the raw-link,
safe-client, Rust DNS, and local-TLS secondary-authentication tests. Set
`OHOS_QEMU_SKIP_BUILD=1` to reuse already-built Rust artifacts.

## Packaging and licensing

Publish `anyconnect-sys` before `anyconnect`; the safe crate's registry package
depends on the matching `anyconnect-sys` version.

The safe Rust wrapper is licensed under MIT OR Apache-2.0. `anyconnect-sys`
contains and links OpenConnect under LGPL-2.1-only. Applications distributing
a static build must satisfy the LGPL relinking/source requirements. See
`crates/anyconnect-sys/vendor/openconnect/COPYING.LGPL`.
