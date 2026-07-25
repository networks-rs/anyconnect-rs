# Native build layout

`build.rs` is intentionally only the dispatcher:

1. read Cargo's target context;
2. select one `PlatformBuild` implementation;
3. invoke the shared build pipeline.

`common.rs` owns platform-neutral work: source verification and staging,
binding generation, dependency aggregation, the OpenConnect Autoconf build,
Cargo metadata, and error reporting.

`platform/mod.rs` defines the `PlatformBuild` contract. Each implementation in
`platform/` owns its target-specific SDK lookup, bindgen flags, libxml2/zlib
discovery, compiler tools and flags, Autoconf adaptations, native artifact
layout, and extra link requirements.

When adding a platform, implement `PlatformBuild` in a new file and add exactly
one selection branch in `platform::select`. Platform checks should not be added
to `common.rs`.
