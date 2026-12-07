use std::{
    ffi::{CString, c_char, c_int, c_void},
    panic::{AssertUnwindSafe, catch_unwind},
    ptr::NonNull,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[cfg(unix)]
use std::{
    ffi::CStr,
    fs::File,
    io::Write,
    os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd},
};

use crate::{
    AuthForm, AuthFormResult, CompressionMode, Error, LogLevel, NetworkConfig, Result, Statistics,
    TokenMode,
    error::{check_zero, string_from_ptr},
};

#[cfg(unix)]
use crate::{DnsResolution, DnsResolver};

type CertificateHandler = dyn FnMut(&CertificateError) -> bool + Send + 'static;
type FormHandler = dyn for<'form> FnMut(&mut AuthForm<'form>) -> AuthFormResult + Send + 'static;
type ConfigHandler = dyn FnMut(&[u8]) -> ConfigWriteResult + Send + 'static;
type BrowserHandler = dyn FnMut(&str) -> bool + Send + 'static;
type SocketHandler = dyn FnMut(i32) + Send + 'static;
type StatisticsHandler = dyn FnMut(Statistics) + Send + 'static;
type EventHandler = dyn FnMut() + Send + 'static;
type TokenLockHandler = dyn FnMut() -> TokenLockResult + Send + 'static;
type TokenUnlockHandler = dyn for<'token> FnMut(Option<&'token str>) -> bool + Send + 'static;
#[cfg(unix)]
type ResolverHandler = dyn DnsResolver;

/// Information supplied when normal server-certificate validation fails.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CertificateError {
    pub reason: String,
    pub fingerprint: Option<String>,
    /// Human-readable certificate details produced by the TLS backend.
    pub details: Option<String>,
    /// DER encoding of the peer certificate.
    pub der: Option<Vec<u8>>,
    /// DER encodings copied from the peer certificate chain.
    pub chain_der: Vec<Vec<u8>>,
}

/// Result of processing a server-provided XML configuration.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConfigWriteResult {
    /// The configuration was persisted or deliberately ignored.
    Accepted,
    /// Persisting the configuration failed.
    Error,
}

impl ConfigWriteResult {
    const fn as_raw(self) -> c_int {
        match self {
            Self::Accepted => 0,
            Self::Error => -1,
        }
    }
}

/// Result returned while obtaining an exclusive software-token storage lock.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TokenLockResult {
    /// The configured token secret is still current.
    Unchanged,
    /// Reload the token from this updated serialized secret before generating
    /// the next code.
    Updated(String),
    /// The token storage could not be locked or read.
    Error,
}

struct CallbackState {
    vpn: *mut anyconnect_sys::openconnect_info,
    certificate: Box<CertificateHandler>,
    server_certificate_hashes: Vec<CString>,
    form: Box<FormHandler>,
    config: Box<ConfigHandler>,
    browser: Option<Box<BrowserHandler>>,
    protect_socket: Option<Box<SocketHandler>>,
    statistics: Option<Box<StatisticsHandler>>,
    setup_tun: Option<Box<EventHandler>>,
    reconnecting: Option<Box<EventHandler>>,
    reconnected: Option<Box<EventHandler>>,
    token_mode: TokenMode,
    token_lock: Option<Box<TokenLockHandler>>,
    token_unlock: Option<Box<TokenUnlockHandler>>,
    #[cfg(unix)]
    resolver: Option<Box<ResolverHandler>>,
}

// Every stored closure is Send. The raw pointer is only dereferenced by an
// exclusive Client operation or by a native callback during that operation.
unsafe impl Send for CallbackState {}

/// Builder for a source-backed OpenConnect client.
pub struct ClientBuilder {
    user_agent: String,
    url: Option<String>,
    protocol: String,
    certificate: Box<CertificateHandler>,
    server_certificate_hashes: Vec<String>,
    form: Box<FormHandler>,
    config: Box<ConfigHandler>,
    browser: Option<Box<BrowserHandler>>,
    protect_socket: Option<Box<SocketHandler>>,
    statistics: Option<Box<StatisticsHandler>>,
    setup_tun: Option<Box<EventHandler>>,
    reconnecting: Option<Box<EventHandler>>,
    reconnected: Option<Box<EventHandler>>,
    token_lock: Option<Box<TokenLockHandler>>,
    token_unlock: Option<Box<TokenUnlockHandler>>,
    #[cfg(unix)]
    resolver: Option<Box<ResolverHandler>>,
}

impl Default for ClientBuilder {
    fn default() -> Self {
        Self {
            user_agent: format!("anyconnect-rs/{}", env!("CARGO_PKG_VERSION")),
            url: None,
            protocol: "anyconnect".to_owned(),
            certificate: Box::new(|_| false),
            server_certificate_hashes: Vec::new(),
            form: Box::new(|_| AuthFormResult::Cancelled),
            config: Box::new(|_| ConfigWriteResult::Accepted),
            browser: None,
            protect_socket: None,
            statistics: None,
            setup_tun: None,
            reconnecting: None,
            reconnected: None,
            token_lock: None,
            token_unlock: None,
            #[cfg(unix)]
            resolver: None,
        }
    }
}

impl ClientBuilder {
    #[must_use]
    pub fn user_agent(mut self, user_agent: impl Into<String>) -> Self {
        self.user_agent = user_agent.into();
        self
    }

    #[must_use]
    pub fn url(mut self, url: impl Into<String>) -> Self {
        self.url = Some(url.into());
        self
    }

    #[must_use]
    pub fn protocol(mut self, protocol: impl Into<String>) -> Self {
        self.protocol = protocol.into();
        self
    }

    /// Accepts a certificate only when `handler` returns true.
    #[must_use]
    pub fn certificate_validator(
        mut self,
        handler: impl FnMut(&CertificateError) -> bool + Send + 'static,
    ) -> Self {
        self.certificate = Box::new(handler);
        self
    }

    /// Accepts an otherwise-untrusted server certificate only when it matches
    /// this OpenConnect fingerprint (`sha1:`, `sha256:` or `pin-sha256:`).
    ///
    /// Configured pins take precedence over [`Self::certificate_validator`]:
    /// if at least one pin is present, a mismatch is always rejected.
    #[must_use]
    pub fn server_certificate_hash(mut self, fingerprint: impl Into<String>) -> Self {
        self.server_certificate_hashes.push(fingerprint.into());
        self
    }

    /// Installs the synchronous authentication-form handler.
    #[must_use]
    pub fn authentication_handler(
        mut self,
        handler: impl for<'form> FnMut(&mut AuthForm<'form>) -> AuthFormResult + Send + 'static,
    ) -> Self {
        self.form = Box::new(handler);
        self
    }

    #[must_use]
    pub fn config_handler(
        mut self,
        handler: impl FnMut(&[u8]) -> ConfigWriteResult + Send + 'static,
    ) -> Self {
        self.config = Box::new(handler);
        self
    }

    /// Opens an SSO URI externally when `handler` returns true.
    #[must_use]
    pub fn external_browser_handler(
        mut self,
        handler: impl FnMut(&str) -> bool + Send + 'static,
    ) -> Self {
        self.browser = Some(Box::new(handler));
        self
    }

    #[must_use]
    pub fn protect_socket_handler(mut self, handler: impl FnMut(i32) + Send + 'static) -> Self {
        self.protect_socket = Some(Box::new(handler));
        self
    }

    #[must_use]
    pub fn statistics_handler(mut self, handler: impl FnMut(Statistics) + Send + 'static) -> Self {
        self.statistics = Some(Box::new(handler));
        self
    }

    #[must_use]
    pub fn setup_tun_handler(mut self, handler: impl FnMut() + Send + 'static) -> Self {
        self.setup_tun = Some(Box::new(handler));
        self
    }

    /// Invoked when an active tunnel enters transport reconnection (`ssl_reconnect`).
    #[must_use]
    pub fn reconnecting_handler(mut self, handler: impl FnMut() + Send + 'static) -> Self {
        self.reconnecting = Some(Box::new(handler));
        self
    }

    #[must_use]
    pub fn reconnected_handler(mut self, handler: impl FnMut() + Send + 'static) -> Self {
        self.reconnected = Some(Box::new(handler));
        self
    }

    /// Installs persistence callbacks for stateful software tokens such as
    /// HOTP. `lock` may return a newer serialized token after taking its
    /// storage lock. `unlock` receives the updated serialized token and must
    /// release that lock; a missing token indicates generation failed.
    #[must_use]
    pub fn token_storage_handlers(
        mut self,
        lock: impl FnMut() -> TokenLockResult + Send + 'static,
        unlock: impl for<'token> FnMut(Option<&'token str>) -> bool + Send + 'static,
    ) -> Self {
        self.token_lock = Some(Box::new(lock));
        self.token_unlock = Some(Box::new(unlock));
        self
    }

    /// Installs a synchronous hostname resolver suitable for mobile VPN
    /// processes. Returning [`DnsResolution::System`] preserves the normal
    /// operating-system lookup for hosts the application does not override.
    #[cfg(unix)]
    #[must_use]
    pub fn dns_resolver(
        mut self,
        resolver: impl for<'hostname> FnMut(&'hostname str) -> DnsResolution + Send + 'static,
    ) -> Self {
        self.resolver = Some(Box::new(resolver));
        self
    }

    /// Installs a reusable Rust DNS resolver implementation.
    #[cfg(unix)]
    #[must_use]
    pub fn dns_resolver_backend(mut self, resolver: impl DnsResolver) -> Self {
        self.resolver = Some(Box::new(resolver));
        self
    }

    pub fn build(self) -> Result<Client> {
        crate::init()?;
        let user_agent = CString::new(self.user_agent)?;
        let server_certificate_hashes = self
            .server_certificate_hashes
            .into_iter()
            .map(CString::new)
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let mut callbacks = Box::new(CallbackState {
            vpn: std::ptr::null_mut(),
            certificate: self.certificate,
            server_certificate_hashes,
            form: self.form,
            config: self.config,
            browser: self.browser,
            protect_socket: self.protect_socket,
            statistics: self.statistics,
            setup_tun: self.setup_tun,
            reconnecting: self.reconnecting,
            reconnected: self.reconnected,
            token_mode: TokenMode::None,
            token_lock: self.token_lock,
            token_unlock: self.token_unlock,
            #[cfg(unix)]
            resolver: self.resolver,
        });
        let private = (&raw mut *callbacks).cast::<c_void>();
        // SAFETY: callbacks and their private state remain boxed until after
        // openconnect_vpninfo_free completes.
        // OpenConnect's vpn_progress() always calls vpninfo->progress with no
        // NULL check. Passing None here causes SIGSEGV on obtain_cookie/HTTPS.
        let raw = unsafe {
            anyconnect_sys::openconnect_vpninfo_new(
                user_agent.as_ptr(),
                Some(validate_certificate),
                Some(write_config),
                Some(process_form),
                Some(anyconnect_sys::anyconnect_rs_discard_progress),
                private,
            )
        };
        let raw = NonNull::new(raw).ok_or_else(|| Error::missing("a VPN client allocation"))?;
        callbacks.vpn = raw.as_ptr();
        let mut client = Client {
            raw,
            callbacks,
            #[cfg(unix)]
            command_fd: None,
            #[cfg(unix)]
            tun_fd: None,
        };
        client.register_optional_callbacks()?;
        if !client.callbacks.server_certificate_hashes.is_empty() {
            // OpenConnect `--servercert` semantics: configured pins are the
            // sole trust source, even for certificates trusted by the system.
            client.set_system_trust(false);
        }
        client.set_protocol(&self.protocol)?;
        if let Some(url) = self.url {
            client.set_url(url)?;
        }
        Ok(client)
    }
}

/// Owning safe wrapper around `openconnect_info`.
pub struct Client {
    raw: NonNull<anyconnect_sys::openconnect_info>,
    callbacks: Box<CallbackState>,
    #[cfg(unix)]
    command_fd: Option<RawFd>,
    #[cfg(unix)]
    tun_fd: Option<OwnedFd>,
}

// A Client may be moved to another thread, but it is deliberately not Sync;
// all native operations require exclusive access and callbacks are Send.
unsafe impl Send for Client {}

impl Client {
    #[must_use]
    pub fn builder() -> ClientBuilder {
        ClientBuilder::default()
    }

    fn register_optional_callbacks(&mut self) -> Result<()> {
        // SAFETY: the client and private callback state are both fully initialized.
        unsafe {
            if self.callbacks.browser.is_some() {
                anyconnect_sys::openconnect_set_external_browser_callback(
                    self.raw.as_ptr(),
                    Some(open_external_browser),
                );
            }
            if self.callbacks.protect_socket.is_some() {
                anyconnect_sys::openconnect_set_protect_socket_handler(
                    self.raw.as_ptr(),
                    Some(protect_socket),
                );
            }
            if self.callbacks.statistics.is_some() {
                anyconnect_sys::openconnect_set_stats_handler(
                    self.raw.as_ptr(),
                    Some(report_statistics),
                );
            }
            if self.callbacks.setup_tun.is_some() {
                anyconnect_sys::openconnect_set_setup_tun_handler(
                    self.raw.as_ptr(),
                    Some(report_setup_tun),
                );
            }
            if self.callbacks.reconnecting.is_some() {
                anyconnect_sys::anyconnect_rs_set_reconnecting_handler(
                    self.raw.as_ptr(),
                    Some(report_reconnecting),
                );
            }
            if self.callbacks.reconnected.is_some() {
                anyconnect_sys::openconnect_set_reconnected_handler(
                    self.raw.as_ptr(),
                    Some(report_reconnected),
                );
            }
            if self.callbacks.token_lock.is_some() {
                let private = (&raw mut *self.callbacks).cast::<c_void>();
                let code = anyconnect_sys::openconnect_set_token_callbacks(
                    self.raw.as_ptr(),
                    private,
                    Some(lock_token),
                    Some(unlock_token),
                );
                check_zero(code, "set software-token storage callbacks")?;
            }
            #[cfg(unix)]
            if self.callbacks.resolver.is_some() {
                anyconnect_sys::openconnect_override_getaddrinfo(
                    self.raw.as_ptr(),
                    Some(resolve_hostname),
                );
            }
        }
        Ok(())
    }

    pub fn set_url(&mut self, url: impl AsRef<str>) -> Result<()> {
        self.call_string(url.as_ref(), "parse server URL", |raw, value| {
            // SAFETY: raw and value are live for this call.
            unsafe { anyconnect_sys::openconnect_parse_url(raw, value) }
        })
    }

    pub fn set_protocol(&mut self, protocol: impl AsRef<str>) -> Result<()> {
        self.call_string(protocol.as_ref(), "set VPN protocol", |raw, value| {
            // SAFETY: raw and value are live for this call.
            unsafe { anyconnect_sys::openconnect_set_protocol(raw, value) }
        })
    }

    #[must_use]
    pub fn protocol(&self) -> Option<String> {
        // SAFETY: returned string is owned by this live client.
        unsafe { string_from_ptr(anyconnect_sys::openconnect_get_protocol(self.raw.as_ptr())) }
    }

    #[must_use]
    pub fn connect_url(&self) -> Option<String> {
        // SAFETY: returned string is owned by this live client.
        unsafe {
            string_from_ptr(anyconnect_sys::openconnect_get_connect_url(
                self.raw.as_ptr(),
            ))
        }
    }

    #[must_use]
    pub fn hostname(&self) -> Option<String> {
        // SAFETY: returned string is owned by this live client.
        unsafe { string_from_ptr(anyconnect_sys::openconnect_get_hostname(self.raw.as_ptr())) }
    }

    #[must_use]
    pub fn dns_name(&self) -> Option<String> {
        // SAFETY: returned string is owned by this live client.
        unsafe { string_from_ptr(anyconnect_sys::openconnect_get_dnsname(self.raw.as_ptr())) }
    }

    #[must_use]
    pub fn port(&self) -> i32 {
        // SAFETY: the native object is live.
        unsafe { anyconnect_sys::openconnect_get_port(self.raw.as_ptr()) }
    }

    #[must_use]
    pub fn url_path(&self) -> Option<String> {
        // SAFETY: returned string is owned by this live client.
        unsafe { string_from_ptr(anyconnect_sys::openconnect_get_urlpath(self.raw.as_ptr())) }
    }

    /// Overrides the server hostname while clearing any cached resolved peer
    /// address. Passing `None` clears the hostname.
    pub fn set_hostname(&mut self, hostname: Option<&str>) -> Result<()> {
        self.call_optional_string(hostname, "set server hostname", |raw, value| {
            // SAFETY: raw and the optional value are live for this call.
            unsafe { anyconnect_sys::openconnect_set_hostname(raw, value) }
        })
    }

    /// Sets the protocol-specific URL path. This is required when handing a
    /// Pulse authentication result to a separate connection instance.
    pub fn set_url_path(&mut self, path: Option<&str>) -> Result<()> {
        self.call_optional_string(path, "set server URL path", |raw, value| {
            // SAFETY: raw and the optional value are live for this call.
            unsafe { anyconnect_sys::openconnect_set_urlpath(raw, value) }
        })
    }

    /// Overrides the local hostname reported to the VPN server.
    pub fn set_local_name(&mut self, name: Option<&str>) -> Result<()> {
        self.call_optional_string(name, "set local hostname", |raw, value| {
            // SAFETY: raw and the optional value are live for this call.
            unsafe { anyconnect_sys::openconnect_set_localname(raw, value) }
        })
    }

    /// Overrides the TLS Server Name Indication independently of the URL
    /// hostname.
    pub fn set_sni(&mut self, name: Option<&str>) -> Result<()> {
        self.call_optional_string(name, "set TLS SNI", |raw, value| {
            // SAFETY: raw and the optional value are live for this call.
            unsafe { anyconnect_sys::openconnect_set_sni(raw, value) }
        })
    }

    /// Replaces the full User-Agent without appending the OpenConnect version.
    pub fn set_exact_user_agent(&mut self, user_agent: impl AsRef<str>) -> Result<()> {
        self.call_string(user_agent.as_ref(), "set exact user agent", |raw, value| {
            // SAFETY: raw and value are live for this call.
            unsafe { anyconnect_sys::openconnect_set_useragent(raw, value) }
        })
    }

    /// Sets the client version reported by protocols which transmit a separate
    /// application version.
    pub fn set_client_version(&mut self, version: impl AsRef<str>) -> Result<()> {
        self.call_string(version.as_ref(), "set client version", |raw, value| {
            // SAFETY: raw and value are live for this call.
            unsafe { anyconnect_sys::openconnect_set_version_string(raw, value) }
        })
    }

    /// Selects the authentication group before the initial protocol request.
    ///
    /// Cisco gateways use this to bind group-specific SAML and AAA state before
    /// returning the first authentication form.
    pub fn set_auth_group(&mut self, group: Option<&str>) -> Result<()> {
        self.call_optional_string(group, "set authentication group", |raw, value| {
            // SAFETY: OpenConnect copies the optional value during this call.
            unsafe { anyconnect_sys::anyconnect_rs_set_authgroup(raw, value) }
        })
    }

    /// Controls whether Cisco XML requests advertise external-browser SSO.
    pub fn set_external_auth_allowed(&mut self, allowed: bool) {
        // SAFETY: the native object is live and exclusively borrowed.
        unsafe {
            anyconnect_sys::anyconnect_rs_set_external_auth_allowed(
                self.raw.as_ptr(),
                u32::from(allowed),
            );
        }
    }

    /// Supplies mobile device metadata used by some gateways for access
    /// policy. Applications should use a stable, privacy-reviewed identifier
    /// rather than a hardware identifier.
    pub fn set_mobile_info(
        &mut self,
        platform_version: impl AsRef<str>,
        device_type: impl AsRef<str>,
        unique_id: impl AsRef<str>,
    ) -> Result<()> {
        let platform_version = CString::new(platform_version.as_ref())?;
        let device_type = CString::new(device_type.as_ref())?;
        let unique_id = CString::new(unique_id.as_ref())?;
        // SAFETY: OpenConnect copies all three strings during this call.
        let code = unsafe {
            anyconnect_sys::openconnect_set_mobile_info(
                self.raw.as_ptr(),
                platform_version.as_ptr(),
                device_type.as_ptr(),
                unique_id.as_ptr(),
            )
        };
        check_zero(code, "set mobile device information")
    }

    pub fn set_cookie(&mut self, cookie: impl AsRef<str>) -> Result<()> {
        let cookie = reusable_cookie(self.protocol().as_deref(), cookie.as_ref());
        self.call_string(&cookie, "set authentication cookie", |raw, value| {
            // SAFETY: raw and value are live for this call.
            unsafe { anyconnect_sys::openconnect_set_cookie(raw, value) }
        })
    }

    #[must_use]
    pub fn cookie(&self) -> Option<String> {
        // SAFETY: returned string is owned by this live client.
        unsafe { string_from_ptr(anyconnect_sys::openconnect_get_cookie(self.raw.as_ptr())) }
    }

    pub fn clear_cookie(&mut self) {
        // SAFETY: the native object is live and exclusively borrowed.
        unsafe { anyconnect_sys::openconnect_clear_cookie(self.raw.as_ptr()) };
    }

    pub fn set_ca_file(&mut self, path: impl AsRef<str>) -> Result<()> {
        self.call_string(path.as_ref(), "set CA file", |raw, value| {
            // SAFETY: raw and value are live for this call.
            unsafe { anyconnect_sys::openconnect_set_cafile(raw, value) }
        })
    }

    pub fn set_http_proxy(&mut self, proxy: impl AsRef<str>) -> Result<()> {
        self.call_string(proxy.as_ref(), "set HTTP proxy", |raw, value| {
            // SAFETY: raw and value are live for this call.
            unsafe { anyconnect_sys::openconnect_set_http_proxy(raw, value) }
        })
    }

    pub fn set_http_auth(&mut self, methods: impl AsRef<str>) -> Result<()> {
        self.call_string(
            methods.as_ref(),
            "set HTTP authentication methods",
            |raw, value| {
                // SAFETY: raw and value are live for this call.
                unsafe { anyconnect_sys::openconnect_set_http_auth(raw, value) }
            },
        )
    }

    pub fn set_proxy_auth(&mut self, methods: impl AsRef<str>) -> Result<()> {
        self.call_string(
            methods.as_ref(),
            "set proxy authentication methods",
            |raw, value| {
                // SAFETY: raw and value are live for this call.
                unsafe { anyconnect_sys::openconnect_set_proxy_auth(raw, value) }
            },
        )
    }

    /// Sets the platform identifier sent in AnyConnect authentication XML.
    ///
    /// In addition to OpenConnect's upstream platform identifiers, the
    /// source-built library accepts `OpenHarmony` for HarmonyOS clients.
    pub fn set_reported_os(&mut self, os: impl AsRef<str>) -> Result<()> {
        self.call_string(os.as_ref(), "set reported OS", |raw, value| {
            // SAFETY: raw and value are live for this call.
            unsafe { anyconnect_sys::openconnect_set_reported_os(raw, value) }
        })
    }

    pub fn set_client_certificate(
        &mut self,
        certificate: impl AsRef<str>,
        private_key: impl AsRef<str>,
    ) -> Result<()> {
        let certificate = CString::new(certificate.as_ref())?;
        let private_key = CString::new(private_key.as_ref())?;
        // SAFETY: OpenConnect copies both strings during this call.
        let code = unsafe {
            anyconnect_sys::openconnect_set_client_cert(
                self.raw.as_ptr(),
                certificate.as_ptr(),
                private_key.as_ptr(),
            )
        };
        check_zero(code, "set client certificate")
    }

    pub fn set_key_password(&mut self, password: impl AsRef<str>) -> Result<()> {
        self.call_string(
            password.as_ref(),
            "set private-key password",
            |raw, value| {
                // SAFETY: raw and value are live for this call.
                unsafe { anyconnect_sys::openconnect_set_key_password(raw, value) }
            },
        )
    }

    /// Configures the second client certificate used by protocols supporting
    /// multiple-certificate authentication.
    pub fn set_secondary_client_certificate(
        &mut self,
        certificate: impl AsRef<str>,
        private_key: impl AsRef<str>,
    ) -> Result<()> {
        let certificate = CString::new(certificate.as_ref())?;
        let private_key = CString::new(private_key.as_ref())?;
        // SAFETY: OpenConnect copies both strings during this call.
        let code = unsafe {
            anyconnect_sys::openconnect_set_mca_cert(
                self.raw.as_ptr(),
                certificate.as_ptr(),
                private_key.as_ptr(),
            )
        };
        check_zero(code, "set secondary client certificate")
    }

    pub fn set_secondary_key_password(&mut self, password: impl AsRef<str>) -> Result<()> {
        self.call_string(
            password.as_ref(),
            "set secondary private-key password",
            |raw, value| {
                // SAFETY: raw and value are live for this call.
                unsafe { anyconnect_sys::openconnect_set_mca_key_password(raw, value) }
            },
        )
    }

    /// Configures automatic software-token generation. HOTP users should also
    /// install storage handlers on [`ClientBuilder`] so counter updates can be
    /// persisted safely.
    pub fn set_token_mode(&mut self, mode: TokenMode, secret: Option<&str>) -> Result<()> {
        let secret = secret.map(CString::new).transpose()?;
        let secret = secret
            .as_ref()
            .map_or(std::ptr::null(), |value| value.as_ptr());
        // SAFETY: the client and optional C string are live for this call.
        let code = unsafe {
            anyconnect_sys::openconnect_set_token_mode(self.raw.as_ptr(), mode.as_raw(), secret)
        };
        check_zero(code, "set software-token mode")?;
        self.callbacks.token_mode = mode;
        Ok(())
    }

    pub fn set_compression_mode(&mut self, mode: CompressionMode) -> Result<()> {
        // SAFETY: the native object is live and mode is a valid upstream enum.
        let code = unsafe {
            anyconnect_sys::openconnect_set_compression_mode(self.raw.as_ptr(), mode.as_raw())
        };
        check_zero(code, "set compression mode")
    }

    /// Limits progress messages produced by the native library. The bundled
    /// progress sink writes accepted messages to stderr and, when
    /// `HANYCONNECT_HOME` is set, to `openconnect-progress.log`.
    pub fn set_log_level(&mut self, level: LogLevel) {
        // SAFETY: the native object is live and level is a valid upstream value.
        unsafe { anyconnect_sys::openconnect_set_loglevel(self.raw.as_ptr(), level.as_raw()) };
    }

    /// Controls XML POST authentication compatibility.
    pub fn set_xml_post(&mut self, enabled: bool) {
        // SAFETY: the native object is live and exclusively borrowed.
        unsafe {
            anyconnect_sys::openconnect_set_xmlpost(self.raw.as_ptr(), i32::from(enabled));
        }
    }

    /// Supplies the SHA-1 of a cached AnyConnect XML profile so the server only
    /// sends it again when it changes.
    pub fn set_xml_config_sha1(&mut self, sha1: &str) -> Result<()> {
        if sha1.len() != 40 || !sha1.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(Error::Invalid(
                "XML configuration SHA-1 must contain exactly 40 hexadecimal characters",
            ));
        }
        let sha1 = CString::new(sha1)?;
        // SAFETY: the C string contains 40 hexadecimal bytes plus its NUL and
        // OpenConnect copies exactly 41 bytes.
        unsafe {
            anyconnect_sys::openconnect_set_xmlsha1(
                self.raw.as_ptr(),
                sha1.as_ptr(),
                i32::try_from(sha1.as_bytes_with_nul().len()).unwrap_or(41),
            );
        }
        Ok(())
    }

    /// Clears a previously supplied XML profile hash.
    pub fn clear_xml_config_sha1(&mut self) {
        let cleared = [0 as c_char; 41];
        // SAFETY: OpenConnect copies exactly the supplied 41-byte array.
        unsafe {
            anyconnect_sys::openconnect_set_xmlsha1(
                self.raw.as_ptr(),
                cleared.as_ptr(),
                i32::try_from(cleared.len()).unwrap_or(41),
            );
        }
    }

    /// Requests an inner tunnel MTU. `None` lets the protocol choose.
    pub fn set_requested_mtu(&mut self, mtu: Option<u32>) -> Result<()> {
        let mtu = mtu.unwrap_or_default();
        let mtu = i32::try_from(mtu)
            .map_err(|_| Error::Invalid("requested MTU does not fit a native integer"))?;
        // SAFETY: the native object is live and exclusively borrowed.
        unsafe { anyconnect_sys::openconnect_set_reqmtu(self.raw.as_ptr(), mtu) };
        Ok(())
    }

    /// Sets the minimum dead-peer-detection interval. `None` disables the
    /// override and leaves protocol negotiation in control.
    pub fn set_dpd_minimum(&mut self, interval: Option<Duration>) -> Result<()> {
        let seconds = duration_seconds(interval.unwrap_or_default(), "DPD interval is too large")?;
        // SAFETY: the native object is live and exclusively borrowed.
        unsafe { anyconnect_sys::openconnect_set_dpd(self.raw.as_ptr(), seconds) };
        Ok(())
    }

    /// Requests perfect forward secrecy for protocols which can negotiate it.
    pub fn set_perfect_forward_secrecy(&mut self, enabled: bool) {
        // SAFETY: the native object is live and exclusively borrowed.
        unsafe { anyconnect_sys::openconnect_set_pfs(self.raw.as_ptr(), u32::from(enabled)) };
    }

    /// Controls whether the outer UDP tunnel copies the inner packet's TOS.
    pub fn set_pass_tos(&mut self, enabled: bool) {
        // SAFETY: the native object is live and exclusively borrowed.
        unsafe {
            anyconnect_sys::openconnect_set_pass_tos(self.raw.as_ptr(), i32::from(enabled));
        }
    }

    /// Changes how far in advance expiring client certificates are reported.
    pub fn set_certificate_expiry_warning(&mut self, interval: Duration) -> Result<()> {
        let seconds = duration_seconds(interval, "certificate expiry warning is too large")?;
        // SAFETY: the native object is live and exclusively borrowed.
        unsafe {
            anyconnect_sys::openconnect_set_cert_expiry_warning(self.raw.as_ptr(), seconds);
        }
        Ok(())
    }

    pub fn disable_ipv6(&mut self) -> Result<()> {
        // SAFETY: the native object is live and exclusively borrowed.
        let code = unsafe { anyconnect_sys::openconnect_disable_ipv6(self.raw.as_ptr()) };
        check_zero(code, "disable IPv6")
    }

    pub fn disable_dtls(&mut self) -> Result<()> {
        // SAFETY: the native object is live and exclusively borrowed.
        let code = unsafe { anyconnect_sys::openconnect_disable_dtls(self.raw.as_ptr()) };
        check_zero(code, "disable DTLS")
    }

    /// Configure Cisco Secure Desktop / trojan wrapper (ics-openconnect `custom_csd_wrapper`).
    ///
    /// `uid` is the user id for the helper process; on Android/OHOS pass `None` to use 0.
    /// `silent` suppresses CSD UI when true.
    pub fn setup_csd(&mut self, wrapper: impl AsRef<str>, uid: Option<u32>) -> Result<()> {
        let wrapper = CString::new(wrapper.as_ref())?;
        let uid = uid.unwrap_or(0) as _;
        // SAFETY: the native object and wrapper path are live for this call.
        let code = unsafe {
            anyconnect_sys::openconnect_setup_csd(self.raw.as_ptr(), uid, 0, wrapper.as_ptr())
        };
        check_zero(code, "setup CSD wrapper")
    }

    /// Set an environment variable for the CSD wrapper process.
    pub fn set_csd_environ(&mut self, name: impl AsRef<str>, value: impl AsRef<str>) -> Result<()> {
        let name = CString::new(name.as_ref())?;
        let value = CString::new(value.as_ref())?;
        // SAFETY: the native object and C strings are live for this call.
        let code = unsafe {
            anyconnect_sys::openconnect_set_csd_environ(
                self.raw.as_ptr(),
                name.as_ptr(),
                value.as_ptr(),
            )
        };
        check_zero(code, "set CSD environment")
    }

    pub fn set_allow_insecure_crypto(&mut self, allow: bool) -> Result<()> {
        // SAFETY: the native object is live and exclusively borrowed.
        let code = unsafe {
            anyconnect_sys::openconnect_set_allow_insecure_crypto(
                self.raw.as_ptr(),
                u32::from(allow),
            )
        };
        check_zero(code, "configure insecure cryptography")
    }

    pub fn set_system_trust(&mut self, enabled: bool) {
        // SAFETY: the native object is live and exclusively borrowed.
        unsafe {
            anyconnect_sys::openconnect_set_system_trust(self.raw.as_ptr(), u32::from(enabled));
        }
    }

    /// Closes active TLS state, forgets the resolved peer and clears all
    /// cookies so authentication can be restarted on this client.
    pub fn reset_connection(&mut self) {
        // SAFETY: the native object is live and exclusively borrowed.
        unsafe { anyconnect_sys::openconnect_reset_ssl(self.raw.as_ptr()) };
    }

    pub fn obtain_cookie(&mut self) -> Result<()> {
        // SAFETY: callbacks and native state remain live for this blocking call.
        let code = unsafe { anyconnect_sys::openconnect_obtain_cookie(self.raw.as_ptr()) };
        check_zero(code, "obtain authentication cookie")
    }

    pub fn make_cstp_connection(&mut self) -> Result<()> {
        // SAFETY: callbacks and native state remain live for this blocking call.
        let code = unsafe { anyconnect_sys::openconnect_make_cstp_connection(self.raw.as_ptr()) };
        check_zero(code, "establish CSTP connection")
    }

    pub fn setup_tun_device(
        &mut self,
        vpnc_script: Option<&str>,
        interface_name: Option<&str>,
    ) -> Result<()> {
        let script = vpnc_script.map(CString::new).transpose()?;
        let interface = interface_name.map(CString::new).transpose()?;
        // SAFETY: optional strings live for the call and OpenConnect copies them.
        let code = unsafe {
            anyconnect_sys::openconnect_setup_tun_device(
                self.raw.as_ptr(),
                script
                    .as_ref()
                    .map_or(std::ptr::null(), |value| value.as_ptr()),
                interface
                    .as_ref()
                    .map_or(std::ptr::null(), |value| value.as_ptr()),
            )
        };
        check_zero(code, "set up TUN device")
    }

    pub fn setup_tun_script(&mut self, script: impl AsRef<str>) -> Result<()> {
        self.call_string(script.as_ref(), "set up TUN script", |raw, value| {
            // SAFETY: raw and value are live for this call.
            unsafe { anyconnect_sys::openconnect_setup_tun_script(raw, value) }
        })
    }

    #[cfg(unix)]
    pub fn setup_tun_fd(&mut self, fd: OwnedFd) -> Result<()> {
        // SAFETY: the descriptor remains owned by self until the client drops.
        let code =
            unsafe { anyconnect_sys::openconnect_setup_tun_fd(self.raw.as_ptr(), fd.as_raw_fd()) };
        check_zero(code, "set up supplied TUN descriptor")?;
        self.tun_fd = Some(fd);
        Ok(())
    }

    /// Attaches a caller-owned TUN descriptor without taking ownership of it.
    ///
    /// Platform VPN APIs normally retain ownership of the descriptor returned
    /// by their tunnel-creation call. Duplicate it before handing it to
    /// OpenConnect so the platform and this client have independent lifetimes.
    #[cfg(unix)]
    pub fn setup_tun_fd_borrowed(&mut self, fd: BorrowedFd<'_>) -> Result<()> {
        self.setup_tun_fd(fd.try_clone_to_owned()?)
    }

    pub fn setup_dtls(&mut self, attempt_period_seconds: i32) -> Result<()> {
        // SAFETY: the native object is live and exclusively borrowed.
        let code = unsafe {
            anyconnect_sys::openconnect_setup_dtls(self.raw.as_ptr(), attempt_period_seconds)
        };
        check_zero(code, "set up DTLS")
    }

    pub fn run_mainloop(
        &mut self,
        reconnect_timeout_seconds: i32,
        reconnect_interval_seconds: i32,
    ) -> Result<()> {
        // SAFETY: callbacks and native state remain live for this blocking call.
        let code = unsafe {
            anyconnect_sys::openconnect_mainloop(
                self.raw.as_ptr(),
                reconnect_timeout_seconds,
                reconnect_interval_seconds,
            )
        };
        check_zero(code, "run VPN main loop")
    }

    /// Copies the current network configuration before the main loop mutates it.
    pub fn network_config(&mut self) -> Result<NetworkConfig> {
        let mut info = std::ptr::null();
        let mut cstp = std::ptr::null();
        let mut dtls = std::ptr::null();
        // SAFETY: all out pointers are valid and data is immediately copied.
        let code = unsafe {
            anyconnect_sys::openconnect_get_ip_info(
                self.raw.as_ptr(),
                &raw mut info,
                &raw mut cstp,
                &raw mut dtls,
            )
        };
        check_zero(code, "read network configuration")?;
        let info =
            NonNull::new(info.cast_mut()).ok_or_else(|| Error::missing("network configuration"))?;
        // SAFETY: the native snapshot remains valid for this exclusive method.
        Ok(unsafe { NetworkConfig::from_raw(info.as_ref(), cstp, dtls) })
    }

    /// Returns the tunnel interface name after it has been set up.
    #[must_use]
    pub fn interface_name(&self) -> Option<String> {
        // SAFETY: returned string is owned by this live client.
        unsafe { string_from_ptr(anyconnect_sys::openconnect_get_ifname(self.raw.as_ptr())) }
    }

    /// Returns the server-provided idle timeout.
    #[must_use]
    pub fn idle_timeout(&self) -> Option<Duration> {
        // SAFETY: the native object is live.
        let seconds = unsafe { anyconnect_sys::openconnect_get_idle_timeout(self.raw.as_ptr()) };
        u64::try_from(seconds)
            .ok()
            .filter(|seconds| *seconds != 0)
            .map(Duration::from_secs)
    }

    /// Returns the absolute authentication expiration time reported by the
    /// server.
    #[must_use]
    pub fn authentication_expiration(&self) -> Option<SystemTime> {
        // SAFETY: the native object is live.
        let seconds = unsafe { anyconnect_sys::openconnect_get_auth_expiration(self.raw.as_ptr()) };
        let seconds = u64::try_from(seconds)
            .ok()
            .filter(|seconds| *seconds != 0)?;
        UNIX_EPOCH.checked_add(Duration::from_secs(seconds))
    }

    #[must_use]
    pub fn peer_certificate_hash(&self) -> Option<String> {
        // SAFETY: returned string is owned by this live client.
        unsafe {
            string_from_ptr(anyconnect_sys::openconnect_get_peer_cert_hash(
                self.raw.as_ptr(),
            ))
        }
    }

    pub fn check_peer_certificate_hash(&self, fingerprint: impl AsRef<str>) -> Result<bool> {
        let fingerprint = CString::new(fingerprint.as_ref())?;
        // SAFETY: the native object and C string are live for this call.
        let code = unsafe {
            anyconnect_sys::openconnect_check_peer_cert_hash(
                self.raw.as_ptr(),
                fingerprint.as_ptr(),
            )
        };
        match code {
            0 => Ok(true),
            1 => Ok(false),
            code => Err(Error::native("check peer certificate fingerprint", code)),
        }
    }

    #[must_use]
    pub fn cstp_cipher(&self) -> Option<String> {
        // SAFETY: returned string is owned by this live client.
        unsafe {
            string_from_ptr(anyconnect_sys::openconnect_get_cstp_cipher(
                self.raw.as_ptr(),
            ))
        }
    }

    #[must_use]
    pub fn dtls_cipher(&self) -> Option<String> {
        // SAFETY: returned string is owned by this live client.
        unsafe {
            string_from_ptr(anyconnect_sys::openconnect_get_dtls_cipher(
                self.raw.as_ptr(),
            ))
        }
    }

    #[must_use]
    pub fn cstp_compression(&self) -> Option<String> {
        // SAFETY: returned string is owned by this live client.
        unsafe {
            string_from_ptr(anyconnect_sys::openconnect_get_cstp_compression(
                self.raw.as_ptr(),
            ))
        }
    }

    #[must_use]
    pub fn dtls_compression(&self) -> Option<String> {
        // SAFETY: returned string is owned by this live client.
        unsafe {
            string_from_ptr(anyconnect_sys::openconnect_get_dtls_compression(
                self.raw.as_ptr(),
            ))
        }
    }

    #[cfg(unix)]
    pub fn command_handle(&mut self) -> Result<CommandHandle> {
        let fd = if let Some(fd) = self.command_fd {
            fd
        } else {
            // SAFETY: the native object is live and owns both pipe endpoints.
            let fd = unsafe { anyconnect_sys::openconnect_setup_cmd_pipe(self.raw.as_ptr()) };
            if fd < 0 {
                return Err(Error::native("create command pipe", fd));
            }
            self.command_fd = Some(fd);
            fd
        };
        // SAFETY: duplicating a live descriptor creates an independent owner.
        let duplicate = unsafe { libc::dup(fd) };
        if duplicate < 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        // SAFETY: `dup` returned a new descriptor now exclusively owned here.
        let file = unsafe { File::from_raw_fd(duplicate) };
        Ok(CommandHandle { file })
    }

    fn call_string(
        &mut self,
        value: &str,
        operation: &'static str,
        call: impl FnOnce(*mut anyconnect_sys::openconnect_info, *const c_char) -> c_int,
    ) -> Result<()> {
        let value = CString::new(value)?;
        check_zero(call(self.raw.as_ptr(), value.as_ptr()), operation)
    }

    fn call_optional_string(
        &mut self,
        value: Option<&str>,
        operation: &'static str,
        call: impl FnOnce(*mut anyconnect_sys::openconnect_info, *const c_char) -> c_int,
    ) -> Result<()> {
        let value = value.map(CString::new).transpose()?;
        let pointer = value
            .as_ref()
            .map_or(std::ptr::null(), |value| value.as_ptr());
        check_zero(call(self.raw.as_ptr(), pointer), operation)
    }
}

fn duration_seconds(duration: Duration, invalid: &'static str) -> Result<i32> {
    i32::try_from(duration.as_secs()).map_err(|_| Error::Invalid(invalid))
}

impl Drop for Client {
    fn drop(&mut self) {
        // SAFETY: raw is uniquely owned and callbacks stay alive through free.
        unsafe { anyconnect_sys::openconnect_vpninfo_free(self.raw.as_ptr()) };
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Command {
    Cancel,
    Pause,
    Detach,
    Statistics,
}

impl Command {
    #[cfg(unix)]
    const fn as_byte(self) -> u8 {
        match self {
            Self::Cancel => anyconnect_sys::OC_CMD_CANCEL,
            Self::Pause => anyconnect_sys::OC_CMD_PAUSE,
            Self::Detach => anyconnect_sys::OC_CMD_DETACH,
            Self::Statistics => anyconnect_sys::OC_CMD_STATS,
        }
    }
}

/// Thread-safe write side of OpenConnect's command pipe.
#[cfg(unix)]
pub struct CommandHandle {
    file: File,
}

#[cfg(unix)]
impl CommandHandle {
    pub fn send(&self, command: Command) -> Result<()> {
        let mut writer = &self.file;
        writer.write_all(&[command.as_byte()])?;
        Ok(())
    }
}

unsafe extern "C" fn validate_certificate(private: *mut c_void, reason: *const c_char) -> c_int {
    let Some(state) = callback_state(private) else {
        return -1;
    };
    if !state.server_certificate_hashes.is_empty() {
        for fingerprint in &state.server_certificate_hashes {
            // SAFETY: the client and configured C string are live for this callback.
            let matches = unsafe {
                anyconnect_sys::openconnect_check_peer_cert_hash(state.vpn, fingerprint.as_ptr())
            };
            if matches == 0 {
                return 0;
            }
        }
        return -1;
    }
    let error = CertificateError {
        // SAFETY: OpenConnect owns this callback argument for the call.
        reason: unsafe { string_from_ptr(reason) }.unwrap_or_default(),
        // SAFETY: the client is live while invoking this callback.
        fingerprint: unsafe {
            string_from_ptr(anyconnect_sys::openconnect_get_peer_cert_hash(state.vpn))
        },
        // SAFETY: all native certificate data is copied while the validation
        // callback keeps the peer certificate and its chain alive.
        details: unsafe { copy_peer_certificate_details(state.vpn) },
        // SAFETY: same callback lifetime as `details`.
        der: unsafe { copy_peer_certificate_der(state.vpn) },
        // SAFETY: OpenConnect documents the chain API as callback-only.
        chain_der: unsafe { copy_peer_certificate_chain(state.vpn) },
    };
    catch_unwind(AssertUnwindSafe(|| (state.certificate)(&error)))
        .map_or(-1, |accepted| if accepted { 0 } else { -1 })
}

unsafe fn copy_peer_certificate_details(
    vpn: *mut anyconnect_sys::openconnect_info,
) -> Option<String> {
    // SAFETY: the validation callback guarantees a live peer certificate.
    let details = unsafe { anyconnect_sys::openconnect_get_peer_cert_details(vpn) };
    if details.is_null() {
        return None;
    }
    // SAFETY: OpenConnect returned a newly allocated C string.
    let copied = unsafe { string_from_ptr(details) };
    // SAFETY: this is the matching deallocator for certificate information.
    unsafe { anyconnect_sys::openconnect_free_cert_info(vpn, details.cast::<c_void>()) };
    copied
}

unsafe fn copy_peer_certificate_der(vpn: *mut anyconnect_sys::openconnect_info) -> Option<Vec<u8>> {
    let mut buffer = std::ptr::null_mut();
    // SAFETY: the validation callback guarantees a live peer certificate and
    // `buffer` is a valid out pointer.
    let length = unsafe { anyconnect_sys::openconnect_get_peer_cert_DER(vpn, &raw mut buffer) };
    let result = usize::try_from(length).ok().and_then(|length| {
        if length == 0 || buffer.is_null() {
            None
        } else {
            // SAFETY: OpenConnect returned exactly `length` initialized bytes.
            Some(unsafe { std::slice::from_raw_parts(buffer, length) }.to_vec())
        }
    });
    if !buffer.is_null() {
        // SAFETY: this is the matching deallocator for the returned DER buffer.
        unsafe { anyconnect_sys::openconnect_free_cert_info(vpn, buffer.cast::<c_void>()) };
    }
    result
}

unsafe fn copy_peer_certificate_chain(vpn: *mut anyconnect_sys::openconnect_info) -> Vec<Vec<u8>> {
    let mut chain = std::ptr::null_mut();
    // SAFETY: the validation callback is the only lifetime in which this
    // operation is valid and `chain` is a valid out pointer.
    let count = unsafe { anyconnect_sys::openconnect_get_peer_cert_chain(vpn, &raw mut chain) };
    let result = usize::try_from(count)
        .ok()
        .filter(|count| *count != 0 && !chain.is_null())
        .map_or_else(Vec::new, |count| {
            // SAFETY: OpenConnect returned `count` contiguous chain entries.
            unsafe { std::slice::from_raw_parts(chain, count) }
                .iter()
                .filter_map(|certificate| {
                    let length = usize::try_from(certificate.der_len).ok()?;
                    if length == 0 || certificate.der_data.is_null() {
                        return None;
                    }
                    // SAFETY: each entry owns `der_len` readable bytes until
                    // the chain is released below.
                    Some(
                        unsafe { std::slice::from_raw_parts(certificate.der_data, length) }
                            .to_vec(),
                    )
                })
                .collect()
        });
    if !chain.is_null() {
        // SAFETY: this matches the successful or partially successful chain
        // allocation above.
        unsafe { anyconnect_sys::openconnect_free_peer_cert_chain(vpn, chain) };
    }
    result
}

unsafe extern "C" fn write_config(
    private: *mut c_void,
    buffer: *const c_char,
    length: c_int,
) -> c_int {
    let Some(state) = callback_state(private) else {
        return -1;
    };
    let Ok(length) = usize::try_from(length) else {
        return -1;
    };
    if length > 0 && buffer.is_null() {
        return -1;
    }
    let bytes: &[u8] = if length == 0 {
        &[]
    } else {
        // SAFETY: OpenConnect supplies exactly `length` readable bytes.
        unsafe { std::slice::from_raw_parts(buffer.cast::<u8>(), length) }
    };
    catch_unwind(AssertUnwindSafe(|| (state.config)(bytes))).map_or(-1, ConfigWriteResult::as_raw)
}

unsafe extern "C" fn process_form(
    private: *mut c_void,
    form: *mut anyconnect_sys::oc_auth_form,
) -> c_int {
    let Some(state) = callback_state(private) else {
        return AuthFormResult::Error.as_raw();
    };
    // SAFETY: the form is exclusively borrowed for this callback.
    let Some(mut form) = (unsafe { AuthForm::from_raw(form) }) else {
        return AuthFormResult::Error.as_raw();
    };
    // OpenConnect records the selected group index separately from the select
    // option value. Keep both synchronized so a preselected/default group is
    // included in the subsequent auth-reply even when the application does
    // not explicitly touch the selector.
    if !form.auth_group_choices().is_empty() {
        let Ok(selection) = usize::try_from(form.auth_group_selection()) else {
            return AuthFormResult::Error.as_raw();
        };
        if form.set_auth_group_selection(selection).is_err() {
            return AuthFormResult::Error.as_raw();
        }
    }
    catch_unwind(AssertUnwindSafe(|| (state.form)(&mut form)))
        .unwrap_or(AuthFormResult::Error)
        .as_raw()
}

unsafe extern "C" fn lock_token(private: *mut c_void) -> c_int {
    let Some(state) = callback_state(private) else {
        return -1;
    };
    let Some(handler) = state.token_lock.as_mut() else {
        return -1;
    };
    let result = catch_unwind(AssertUnwindSafe(handler)).unwrap_or(TokenLockResult::Error);
    match result {
        TokenLockResult::Unchanged => 0,
        TokenLockResult::Updated(secret) => {
            let Ok(secret) = CString::new(secret) else {
                return -1;
            };
            // SAFETY: OpenConnect explicitly permits refreshing the token
            // secret from its lock callback, while keeping the mode unchanged.
            unsafe {
                anyconnect_sys::openconnect_set_token_mode(
                    state.vpn,
                    state.token_mode.as_raw(),
                    secret.as_ptr(),
                )
            }
        }
        TokenLockResult::Error => -1,
    }
}

unsafe extern "C" fn unlock_token(private: *mut c_void, new_token: *const c_char) -> c_int {
    let Some(state) = callback_state(private) else {
        return -1;
    };
    let Some(handler) = state.token_unlock.as_mut() else {
        return -1;
    };
    // SAFETY: OpenConnect owns this optional serialized token for the call.
    let new_token = unsafe { string_from_ptr(new_token) };
    catch_unwind(AssertUnwindSafe(|| handler(new_token.as_deref())))
        .map_or(-1, |persisted| if persisted { 0 } else { -1 })
}

unsafe extern "C" fn open_external_browser(
    _vpn: *mut anyconnect_sys::openconnect_info,
    uri: *const c_char,
    private: *mut c_void,
) -> c_int {
    let Some(state) = callback_state(private) else {
        return -1;
    };
    // SAFETY: OpenConnect owns the URI for this callback.
    let uri = unsafe { string_from_ptr(uri) }.unwrap_or_default();
    let Some(handler) = state.browser.as_mut() else {
        return -1;
    };
    catch_unwind(AssertUnwindSafe(|| handler(&uri)))
        .map_or(-1, |opened| if opened { 0 } else { -1 })
}

#[cfg(unix)]
unsafe extern "C" fn resolve_hostname(
    private: *mut c_void,
    node: *const c_char,
    service: *const c_char,
    hints: *const anyconnect_sys::addrinfo,
    result: *mut *mut anyconnect_sys::addrinfo,
) -> c_int {
    if result.is_null() {
        return libc::EAI_FAIL;
    }
    let system = || {
        // SAFETY: OpenConnect supplies getaddrinfo-compatible arguments and
        // releases successful results with the matching system freeaddrinfo.
        unsafe {
            libc::getaddrinfo(
                node,
                service,
                hints.cast::<libc::addrinfo>(),
                result.cast::<*mut libc::addrinfo>(),
            )
        }
    };
    if node.is_null() {
        return system();
    }
    let Some(state) = callback_state(private) else {
        return system();
    };
    let Some(handler) = state.resolver.as_mut() else {
        return system();
    };
    // SAFETY: OpenConnect supplies a NUL-terminated hostname for this call.
    let hostname = unsafe { CStr::from_ptr(node) }
        .to_string_lossy()
        .into_owned();
    let resolution = catch_unwind(AssertUnwindSafe(|| handler.resolve(&hostname)));
    match resolution {
        Ok(DnsResolution::System) => system(),
        Ok(DnsResolution::NotFound) => libc::EAI_NONAME,
        Ok(DnsResolution::Failed) | Err(_) => libc::EAI_FAIL,
        Ok(DnsResolution::Addresses(addresses)) if addresses.is_empty() => libc::EAI_NONAME,
        Ok(DnsResolution::Addresses(addresses)) => {
            // SAFETY: arguments retain the same lifetime and allocation rules
            // as the system resolver path above.
            unsafe { resolve_ip_addresses(&addresses, service, hints, result) }
        }
    }
}

#[cfg(unix)]
unsafe fn resolve_ip_addresses(
    addresses: &[std::net::IpAddr],
    service: *const c_char,
    hints: *const anyconnect_sys::addrinfo,
    result: *mut *mut anyconnect_sys::addrinfo,
) -> c_int {
    let mut head = std::ptr::null_mut::<libc::addrinfo>();
    let mut tail = std::ptr::null_mut::<libc::addrinfo>();
    let mut last_error = libc::EAI_NONAME;

    for address in addresses {
        let Ok(address) = CString::new(address.to_string()) else {
            last_error = libc::EAI_FAIL;
            continue;
        };
        let mut resolved = std::ptr::null_mut::<libc::addrinfo>();
        // SAFETY: the numeric address, optional service, hints and out pointer
        // follow the system getaddrinfo contract.
        let code = unsafe {
            libc::getaddrinfo(
                address.as_ptr(),
                service,
                hints.cast::<libc::addrinfo>(),
                &raw mut resolved,
            )
        };
        if code != 0 {
            last_error = code;
            if !resolved.is_null() {
                // SAFETY: this unexpected partial result still came from
                // getaddrinfo and must use its matching deallocator.
                unsafe { libc::freeaddrinfo(resolved) };
            }
            continue;
        }
        if resolved.is_null() {
            continue;
        }
        if head.is_null() {
            head = resolved;
        } else {
            // SAFETY: tail points to the last live entry of the accumulated
            // getaddrinfo list.
            unsafe { (*tail).ai_next = resolved };
        }
        tail = resolved;
        // SAFETY: getaddrinfo returns an acyclic, NUL-terminated linked list.
        unsafe {
            while !(*tail).ai_next.is_null() {
                tail = (*tail).ai_next;
            }
        }
    }

    if head.is_null() {
        last_error
    } else {
        // SAFETY: both pointer types are ABI views of the platform addrinfo
        // structure and OpenConnect will release the list with freeaddrinfo.
        unsafe { *result = head.cast::<anyconnect_sys::addrinfo>() };
        0
    }
}

unsafe extern "C" fn protect_socket(private: *mut c_void, fd: c_int) {
    let Some(state) = callback_state(private) else {
        return;
    };
    if let Some(handler) = state.protect_socket.as_mut() {
        let _ = catch_unwind(AssertUnwindSafe(|| handler(fd)));
    }
}

unsafe extern "C" fn report_statistics(
    private: *mut c_void,
    metrics: *const anyconnect_sys::oc_stats,
) {
    let Some(state) = callback_state(private) else {
        return;
    };
    let Some(metrics) = NonNull::new(metrics.cast_mut()) else {
        return;
    };
    if let Some(handler) = state.statistics.as_mut() {
        // SAFETY: stats is live for the callback and immediately copied.
        let metrics = Statistics::from(unsafe { metrics.as_ref() });
        let _ = catch_unwind(AssertUnwindSafe(|| handler(metrics)));
    }
}

unsafe extern "C" fn report_setup_tun(private: *mut c_void) {
    invoke_event(private, |state| state.setup_tun.as_mut());
}

unsafe extern "C" fn report_reconnecting(private: *mut c_void) {
    invoke_event(private, |state| state.reconnecting.as_mut());
}

unsafe extern "C" fn report_reconnected(private: *mut c_void) {
    invoke_event(private, |state| state.reconnected.as_mut());
}

fn invoke_event(
    private: *mut c_void,
    select: impl FnOnce(&mut CallbackState) -> Option<&mut Box<EventHandler>>,
) {
    let Some(state) = callback_state(private) else {
        return;
    };
    if let Some(handler) = select(state) {
        let _ = catch_unwind(AssertUnwindSafe(handler));
    }
}

fn callback_state<'a>(private: *mut c_void) -> Option<&'a mut CallbackState> {
    let mut private = NonNull::new(private.cast::<CallbackState>())?;
    // SAFETY: every registered callback receives the boxed state pointer.
    Some(unsafe { private.as_mut() })
}

/// OpenConnect accepts either a bare protocol cookie or a semicolon-separated
/// cookie list. Its generic cookie splitter treats every `=` as a name/value
/// delimiter, so a bare, padded AnyConnect session token (for example an
/// ocserv Base64 token ending in `=`) would otherwise be parsed as a cookie
/// with the token prefix as its name. Preserve already named cookie lists and
/// make the AnyConnect `webvpn` name explicit for every bare token.
fn reusable_cookie(protocol: Option<&str>, cookie: &str) -> String {
    let is_anyconnect = protocol.is_some_and(|value| value.eq_ignore_ascii_case("anyconnect"));
    let has_webvpn_name = cookie
        .split(';')
        .any(|part| part.trim_start().starts_with("webvpn="));
    if is_anyconnect && !has_webvpn_name {
        format!("webvpn={cookie}")
    } else {
        cookie.to_owned()
    }
}

#[cfg(test)]
mod cookie_tests {
    use super::reusable_cookie;

    #[test]
    fn names_bare_anyconnect_cookie_before_native_handoff() {
        assert_eq!(
            reusable_cookie(
                Some("anyconnect"),
                "ADHG9WNRf9CEEL8ViHWI9UfUqIm3RfdHJCClsHQB5BU="
            ),
            "webvpn=ADHG9WNRf9CEEL8ViHWI9UfUqIm3RfdHJCClsHQB5BU="
        );
    }

    #[test]
    fn preserves_named_anyconnect_cookie_list() {
        let cookie = "openconnect_strapkey=key; webvpn=session==";
        assert_eq!(reusable_cookie(Some("anyconnect"), cookie), cookie);
    }

    #[test]
    fn does_not_rewrite_other_protocol_cookies() {
        let cookie = "SVPNCOOKIE=session==";
        assert_eq!(reusable_cookie(Some("fortinet"), cookie), cookie);
    }
}
