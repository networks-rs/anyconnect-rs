//! Raw, build-time generated bindings to OpenConnect's public C API.
//!
//! The declarations are generated from the vendored upstream
//! `openconnect.h`; the native library is compiled from that same source tree.
//! Prefer the safe `anyconnect` crate.

#![allow(
    non_camel_case_types,
    non_snake_case,
    non_upper_case_globals,
    clippy::doc_markdown,
    clippy::missing_safety_doc,
    clippy::pub_underscore_fields,
    clippy::too_many_arguments
)]

// Keep OpenSSL's native link metadata in the final link. OpenConnect calls
// OpenSSL from its C archive even though this Rust module does not call it.
use openssl_sys as _;

include!(concat!(env!("OUT_DIR"), "/bindings.rs"));

// No-op `openconnect_progress_vfn` implemented in `progress_stub.c`.
// OpenConnect's `vpn_progress()` always calls `vpninfo->progress` without a
// NULL check; safe wrappers must install this (or another) non-null logger.
unsafe extern "C" {
    pub fn anyconnect_rs_discard_progress(
        privdata: *mut ::std::os::raw::c_void,
        level: ::std::os::raw::c_int,
        fmt: *const ::std::os::raw::c_char,
        ...
    );
}
