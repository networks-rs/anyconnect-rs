# Pinned source

`vendor/openconnect` is a Git submodule pinned to the official OpenConnect 9.20
tag. It is the implementation used for the AnyConnect protocol and the sole
input for the generated Rust FFI declarations.

- Release: `v9.20`
- Commit: `8ae87c089bac597d9e09902bbedd03e0c45d8269`
- Git tree: `783e1dc3293736a2b0e21be8a20582270ccf204a`
- Repository: <https://gitlab.com/openconnect/openconnect.git>
- Archive: `openconnect-9.20.tar.gz`
- SHA-256: `607a1c96d7615a136810a83c412a38336e987f949fc79c8547e807f5349e506a`
- License: LGPL-2.1-only (`vendor/openconnect/COPYING.LGPL`)

The upstream Git tag does not contain the Autoconf output shipped in the
official release archive. `build-aux/openconnect-9.20` contains only those
generated release files. The build script merges the pinned Git tree and this
release overlay under `OUT_DIR` before compiling. This preserves the previous
release-tarball build without requiring Autoconf, Automake, or Libtool on
consumer machines. Files present in both inputs are byte-identical.

The vendored tree carries two namespaced `anyconnect_rs_*` library extensions:

- initialize `vpninfo->authgroup` before the first Cisco XML POST, matching the
  OpenConnect CLI `--authgroup` behavior;
- control `vpninfo->no_external_auth`, matching the CLI
  `--no-external-auth` behavior.

They only expose state that the upstream CLI already configures directly.
Keeping the symbols namespaced avoids claiming an upstream OpenConnect ABI and
keeps future source updates easy to audit.

It also extends the reported-OS allow-list with `OpenHarmony`. OpenConnect 9.20
otherwise rejects that platform identifier before serializing the AnyConnect
authentication XML. This does not add or change a public ABI.

For Git checkouts, initialize the source with:

```text
git submodule update --init --recursive
./scripts/verify-openconnect-source.sh
```

Cargo packages contain the flattened source and release overlay, so registry
consumers do not need Git or submodule initialization.

The build deliberately disables optional system-dependent integrations
(GnuTLS, libproxy, PKCS#11, software tokens, PC/SC, GSSAPI and LZ4). The
built-in JSON parser and OpenSSL backend are used. libxml2 and zlib remain
required by upstream.

OpenSSL remains an intentional native boundary: OpenConnect's TLS and DTLS
implementations call the OpenSSL C ABI directly. `openssl-sys` supplies its
headers, link metadata, and optional `openssl-src` build; the safe `anyconnect`
crate uses Hickory for Rust DNS and Rustls/rcgen for its TLS test server rather
than calling the high-level `openssl` crate.

On Android, `openssl-src` intentionally disables OpenSSL's `FILE *` helpers.
The two `src/android_openssl_stdio.*` shim files restore the four helpers used
by OpenConnect in terms of OpenSSL's public BIO API; the pinned OpenConnect
source itself remains unmodified.

## Bundled OpenHarmony libxml2

OpenConnect requires libxml2 for authentication forms and protocol
configuration XML. The OpenHarmony Native SDK does not ship its public
development headers or link library, so `anyconnect-sys` carries the minimal
libxml2 2.15.3 source set needed to produce a static library for OHOS targets.

The source is compiled with the selected OHOS Clang toolchain and linked into
the final native artifact. No build-time download or CMake invocation is
required. Consumers can still provide `ANYCONNECT_LIBXML2_DIR`; enabling
`vendored-libxml2` forces the bundled source instead.

Version, checksum, configuration, omitted components, and licensing are
recorded in `vendor/libxml2/SOURCE.md` and `vendor/libxml2/Copyright`.
