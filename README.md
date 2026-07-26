# anyconnect-rs

Safe Rust bindings for the Cisco AnyConnect-compatible protocol implemented by
[OpenConnect](https://www.infradead.org/openconnect/).

This workspace follows the conventional split used by `rust-openssl`:

- `anyconnect-sys` generates raw FFI declarations from the pinned upstream
  `openconnect.h` and compiles the matching OpenConnect source tree.
- `anyconnect` owns the native context, keeps callback state alive, contains
  callback panics at the FFI boundary, and copies borrowed native data into
  Rust-owned values.

No Cisco proprietary client source is included. `vendor/openconnect` is pinned
to the official LGPL-2.1 OpenConnect 9.20 tag and implements its `anyconnect`
protocol backend.

## Build

When building from a Git checkout, initialize the pinned OpenConnect source:

```text
git submodule update --init --recursive
./scripts/verify-openconnect-source.sh
```

Cargo registry packages already contain a flattened source snapshot, so
crates.io users do not need Git or submodule initialization.

The source build needs a C compiler, POSIX shell, `make`, `pkg-config`, libxml2
headers and zlib headers. OpenSSL is discovered through `openssl-sys` using the
same environment variables as `rust-openssl`.

OpenSSL is confined to `anyconnect-sys`: OpenConnect 9.20 implements its native
TLS/DTLS transport with the OpenSSL C ABI. The safe Rust layer does not use the
`openssl` crate. Its TLS integration tests use Rustls and generate test
certificates with `rcgen`.

On common platforms:

```text
# Debian/Ubuntu
apt install build-essential pkg-config libxml2-dev zlib1g-dev libssl-dev

# macOS
brew install pkgconf openssl@3
```

To compile OpenSSL from its vendored source as well:

```text
cargo build --features vendored-openssl
```

OpenConnect is linked statically by default. Disable default features to build
its shared library instead. Native dependency prefixes can be overridden with
`ANYCONNECT_LIBXML2_DIR`, `ANYCONNECT_ZLIB_DIR`, and
`ANYCONNECT_OPENSSL_DIR`. Each variable also accepts Cargo's target-prefixed
form, such as `AARCH64_UNKNOWN_LINUX_GNU_ANYCONNECT_LIBXML2_DIR`.

`ANYCONNECT_SOURCE_DIR` selects another compatible OpenConnect source tree,
`ANYCONNECT_LIB_DIR` selects an already-built native artifact, and
`ANYCONNECT_SYS_NO_LINK=1` generates/checks the raw API without linking.

## Supported targets

The source-build matrix follows the architectures supported by the local
`cronet-rs` workspace:

| Platform | Architectures | Rust targets |
| --- | --- | --- |
| Linux | x86-64, ARM64 | `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu` |
| macOS | x86-64, Apple Silicon | `x86_64-apple-darwin`, `aarch64-apple-darwin` |
| Android | x86, x86-64, ARMv7, ARM64 | `i686-linux-android`, `x86_64-linux-android`, `armv7-linux-androideabi`, `aarch64-linux-android` |
| iOS | x86-64 Simulator, ARM64 Simulator/device | `x86_64-apple-ios`, `aarch64-apple-ios-sim`, `aarch64-apple-ios` |
| Windows | x86-64, ARM64 | `x86_64-pc-windows-gnu`, `aarch64-pc-windows-gnullvm` |
| OpenHarmony | ARMv7, ARM64, x86-64 | `armv7-unknown-linux-ohos`, `aarch64-unknown-linux-ohos`, `x86_64-unknown-linux-ohos` |

OpenConnect's upstream Windows source build uses Autoconf and MinGW rather
than MSVC. The Windows row therefore matches cronet-rs's x86-64 and ARM64
architecture coverage with Rust's GNU/gnullvm ABIs, not its MSVC target
triples.

The checked-in verification entry points are:

```text
./scripts/verify-openconnect-source.sh
./scripts/verify-docker-linux.sh
./scripts/verify-android.sh
./scripts/verify-ios.sh
./scripts/verify-windows.sh
./scripts/verify-ohos.sh
./scripts/verify-ohos-qemu.sh
```

Both OpenConnect linkage modes are exercised. Android produces all four ABI
packages and supports device/emulator runtime checks through
`tests/mobile-e2e/android/run.sh`; iOS builds all three targets and runs the
ARM64 Simulator harness. Linux and Windows execute their safe-API smoke suites
under architecture-matched Docker containers.

## Windows

Windows cross-builds require Zig, `cargo-zigbuild`, CMake, Ninja, LLVM tools,
LLD, and Docker. Run the complete x86-64 and ARM64 build/runtime matrix with:

```text
cargo install cargo-zigbuild
./scripts/verify-windows.sh
```

The script builds zlib 1.3.2 and libxml2 2.15.3 from pinned upstream source.
For ARM64 it also builds OpenSSL 3.6.3 from the exact checksummed
`openssl-src` crate used by rust-openssl, because that crate does not currently
map the `aarch64-pc-windows-gnullvm` Rust target to OpenSSL's supported
`mingwarm64` configuration. It then builds vendored OpenConnect 9.20 in static
and DLL modes, validates the PE machine type and import tables, and runs each
program in an architecture-matched Debian Trixie/Wine 10 container.

Static packages contain no OpenConnect, OpenSSL, libxml2, or zlib DLL
dependency. Dynamic packages contain `libopenconnect-0.dll`; OpenSSL, libxml2,
and zlib remain statically closed inside that DLL. Verified artifacts and the
OpenConnect LGPL license are written to `target/windows-packages`.

Set `ANYCONNECT_WINDOWS_SKIP_DOCKER=1` for build and PE auditing only, or
`ANYCONNECT_WINDOWS_TARGETS` to select one target.

## OpenHarmony / OHOS

The source build and safe wrapper support the three Rust targets exposed by
the OpenHarmony Native SDK:

- `armv7-unknown-linux-ohos` (`armeabi-v7a`)
- `aarch64-unknown-linux-ohos` (`arm64-v8a`)
- `x86_64-unknown-linux-ohos` (`x86_64`)

Set the Native SDK root, then build and audit all three packages:

```text
export OHOS_SDK_NATIVE=/path/to/sdk/default/openharmony/native
./scripts/verify-ohos.sh
```

The script builds a pinned static libxml2 dependency, uses vendored OpenSSL,
generates bindings against the target sysroot, and compiles the vendored
OpenConnect source. The resulting archives and HAP libraries are written to
`target/ohos-packages`. OpenSSL, libxml2, and OpenConnect are inside the runner;
zlib is deliberately not bundled. The final OHOS shared object has
`DT_NEEDED: libz.so` and resolves the zlib supplied by the operating system.

To validate the native library inside the OHOS application linker namespace,
run the HAP harness on a connected device or emulator:

```text
export HVIGORW=/path/to/DevEco-Studio/Contents/tools/hvigor/bin/hvigorw
export NODE_HOME=/path/to/DevEco-Studio/Contents/tools/node
./tests/ohos-e2e/run.sh
```

`OHOS_E2E_TARGET` selects the HAP ABI and defaults to AArch64. The harness does
not package `libz.so`, so a `PASS` also verifies that the system library is
visible to the application.

For full-system QEMU validation, place the `armv7a_virt`, `arm64_virt`, and
`x86_64_virt` OpenHarmony packages in one directory and run:

```text
export OHOS_QEMU_PACKAGES_DIR=/path/to/qemu/packages
./scripts/verify-ohos-qemu.sh
```

The QEMU script boots each architecture in snapshot mode on a private HDC
port and runs the raw-link smoke test, safe-client smoke test, and the complete
local-TLS secondary-authentication E2E suite. The test package still depends
only on the system `libz.so` and `libc.so`. Set `OHOS_QEMU_SKIP_BUILD=1` to
reuse existing packages.

## Usage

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
    // Production applications should validate normally or compare a
    // previously pinned fingerprint here. The default rejects TLS errors.
    .build()?;

client.obtain_cookie()?;
client.make_cstp_connection()?;
let network = client.network_config()?;
println!("assigned address: {:?}", network.address);

# Ok::<(), anyconnect::Error>(())
```

OpenConnect's main loop is blocking. Move `Client` to a dedicated thread and
use a `CommandHandle` to send cancel, pause, detach, or statistics commands.

### Mobile integration

The safe wrapper exposes the non-UI controls needed by Android, iOS, and
OpenHarmony VPN services:

- a `DnsResolver` trait for platform resolvers and a Hickory-based Rust DNS
  backend, with system fallback only when the application explicitly requests
  it;
- socket protection, caller-owned TUN descriptors, requested MTU, DPD, PFS,
  TOS propagation, and connection reset;
- mobile platform/device metadata, exact User-Agent, client version, SNI,
  hostname, local-name, and protocol URL-path overrides;
- authentication expiration, idle timeout, interface name, negotiated
  compression, and native build-capability queries;
- copied peer-certificate details, DER, and certificate-chain DER inside the
  validation callback;
- XML profile hash caching, XML POST compatibility, certificate-expiry warning,
  and native log-level selection.

For example, an application DNS resolver can keep private VPN names out of the
normal resolver while preserving operating-system behavior for proxy hosts:

```rust,no_run
use std::net::{IpAddr, Ipv4Addr};

use anyconnect::{Client, DnsResolution};

let mut client = Client::builder()
    .url("https://vpn.corp.example")
    .dns_resolver(|hostname| {
        if hostname == "vpn.corp.example" {
            DnsResolution::Addresses(vec![IpAddr::V4(Ipv4Addr::new(10, 0, 0, 10))])
        } else {
            DnsResolution::System
        }
    })
    .protect_socket_handler(|fd| {
        // Ask the mobile VPN service to keep this socket outside the tunnel.
        let _ = fd;
    })
    .build()?;

client.set_mobile_info("OpenHarmony 6", "phone", "app-scoped-device-id")?;
client.set_requested_mtu(Some(1280))?;

# Ok::<(), anyconnect::Error>(())
```

The default `rust-dns` feature exposes `HickoryDnsResolver`. A mobile service
can construct it from DNS servers supplied by the active network:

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

When the VPN platform must protect resolver sockets itself, implement
`DnsResolver` with the platform network API or keep using the closure form.
This avoids sending bootstrap DNS into the tunnel being established.

`build_capabilities()` distinguishes protocol-advertised authentication
features from optional token and hardware-key backends compiled into the
native artifact. CSD/HostScan and embedded WebView orchestration are
deliberately not exposed by this non-UI API.

### Secondary authentication

Authentication callbacks expose the complete OpenConnect second-auth state:

- `FormOption::is_second_auth()` distinguishes fields belonging to the second
  authentication service.
- `is_ignored()` reflects the selected group's `second-auth`, `noaaa`, and
  fixed/editable `secondary_username` policy. Applications should not prompt
  for ignored fields.
- `auth_group_choices()` exposes group override labels, authentication type,
  secondary username policy, and `noaaa`. Call `set_auth_group()` to write the
  protocol value; return `NewGroup` if the server must refresh the form.
- `is_challenge()` and normal option names cover OTP (`answer`), PIN
  (`whichpin`/`verify_pin`), password change
  (`new_password`/`verify_password`), and next-token rounds.

OATH codes can be generated inside OpenConnect:

```rust,no_run
use anyconnect::{Client, TokenLockResult, TokenMode};

let mut client = Client::builder()
    .token_storage_handlers(
        || TokenLockResult::Unchanged,
        |updated_secret| {
            // Persist an HOTP counter update here, then release the lock.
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

`TokenMode` also represents TOTP, SecurID, YubiOATH, and OIDC; unavailable
native backends return a normal `Error::Native`. Multiple-certificate
authentication is configured with `set_secondary_client_certificate()` and,
for encrypted keys, `set_secondary_key_password()`.

The `second_auth_e2e` integration suite starts an in-process Rustls AnyConnect
server and generates its X.509 material with `rcgen`. It checks group switching
and suppression policies, all password challenge mappings, TOTP generation,
deterministic HOTP generation and counter persistence, and the signed
second-client-certificate exchange:

```text
cargo test -p anyconnect --test second_auth_e2e
```

## Licensing

The safe Rust wrapper is MIT OR Apache-2.0. `anyconnect-sys` includes and links
OpenConnect under LGPL-2.1-only; applications distributing a static build must
comply with the LGPL's relinking/source requirements. See
`crates/anyconnect-sys/vendor/openconnect/COPYING.LGPL`.
