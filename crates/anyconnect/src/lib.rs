//! Safe Rust bindings for the AnyConnect-compatible OpenConnect client.
//!
//! The native library and these bindings are generated from the same pinned
//! OpenConnect source release. Start with [`Client::builder`], provide an
//! authentication-form callback, then run the authentication and connection
//! phases explicitly.

#![allow(clippy::doc_markdown)]

mod client;
#[cfg(unix)]
mod dns;
mod error;
mod form;
mod types;

#[cfg(unix)]
pub use client::CommandHandle;
pub use client::{
    CertificateError, Client, ClientBuilder, Command, ConfigWriteResult, TokenLockResult,
};
#[cfg(unix)]
pub use dns::DnsResolver;
#[cfg(all(unix, feature = "rust-dns"))]
pub use dns::{DnsResolverError, HickoryDnsResolver};
pub use error::{Error, Result};
pub use form::{AuthForm, AuthFormResult, Choice, FormOption, FormOptionFlags, FormOptionKind};
#[cfg(unix)]
pub use types::DnsResolution;
pub use types::{
    BuildCapabilities, CompressionMode, LogLevel, NetworkConfig, OathSupport, Protocol,
    ProtocolFeatures, Route, Statistics, TokenMode, VpnOption,
};

use std::sync::OnceLock;

struct RawProtocols(*mut anyconnect_sys::oc_vpn_proto);

impl Drop for RawProtocols {
    fn drop(&mut self) {
        // SAFETY: this pointer came from openconnect_get_supported_protocols.
        unsafe { anyconnect_sys::openconnect_free_supported_protocols(self.0) };
    }
}

/// Initializes OpenConnect's process-wide TLS backend.
///
/// Initialization is performed once and the result is cached.
pub fn init() -> Result<()> {
    static RESULT: OnceLock<i32> = OnceLock::new();
    let code = *RESULT.get_or_init(|| {
        // SAFETY: upstream explicitly defines this as process-wide initialization.
        unsafe { anyconnect_sys::openconnect_init_ssl() }
    });
    error::check_zero(code, "initialize TLS")
}

/// Returns the linked OpenConnect version string.
#[must_use]
pub fn version() -> String {
    // SAFETY: OpenConnect returns a process-lifetime, NUL-terminated string.
    unsafe { error::string_from_ptr(anyconnect_sys::openconnect_get_version()) }.unwrap_or_default()
}

/// Returns optional native features compiled into the linked OpenConnect
/// library.
#[must_use]
pub fn build_capabilities() -> BuildCapabilities {
    BuildCapabilities::detect()
}

/// Returns the protocols compiled into the source-built native library.
pub fn supported_protocols() -> Result<Vec<Protocol>> {
    init()?;
    let mut raw = std::ptr::null_mut();
    // SAFETY: `raw` is a valid out pointer and is released by the matching API.
    let count = unsafe { anyconnect_sys::openconnect_get_supported_protocols(&raw mut raw) };
    if count < 0 {
        return Err(Error::native("query supported protocols", count));
    }
    if count > 0 && raw.is_null() {
        return Err(Error::missing("supported protocol array"));
    }

    let guard = RawProtocols(raw);
    let count = usize::try_from(count).unwrap_or_default();
    if count == 0 {
        return Ok(Vec::new());
    }
    // SAFETY: upstream reports `count` contiguous elements through `raw`.
    let protocols = unsafe { std::slice::from_raw_parts(guard.0, count) };
    Ok(protocols.iter().map(Protocol::from_raw).collect())
}

#[cfg(test)]
mod tests {
    #[test]
    fn linked_version_is_available() {
        assert!(!crate::version().is_empty());
    }

    #[test]
    fn anyconnect_protocol_is_compiled_in() {
        let protocols = crate::supported_protocols().unwrap();
        assert!(
            protocols
                .iter()
                .any(|protocol| protocol.name == "anyconnect")
        );
    }

    #[test]
    fn source_build_reports_builtin_oath_support() {
        let capabilities = crate::build_capabilities();
        assert_eq!(capabilities.oath, crate::OathSupport::BuiltIn);
        assert!(capabilities.supports_token_mode(crate::TokenMode::Totp));
        assert!(capabilities.supports_token_mode(crate::TokenMode::Hotp));
        assert!(capabilities.supports_token_mode(crate::TokenMode::Oidc));
    }
}
