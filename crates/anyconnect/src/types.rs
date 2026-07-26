use std::collections::HashSet;

#[cfg(unix)]
use std::net::IpAddr;

use crate::error::string_from_ptr;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Protocol {
    pub name: String,
    pub pretty_name: String,
    pub description: String,
    pub features: ProtocolFeatures,
}

impl Protocol {
    pub(crate) fn from_raw(raw: &anyconnect_sys::oc_vpn_proto) -> Self {
        Self {
            // SAFETY: protocol fields remain live until the containing array is freed.
            name: unsafe { string_from_ptr(raw.name) }.unwrap_or_default(),
            // SAFETY: same ownership as `name`.
            pretty_name: unsafe { string_from_ptr(raw.pretty_name) }.unwrap_or_default(),
            // SAFETY: same ownership as `name`.
            description: unsafe { string_from_ptr(raw.description) }.unwrap_or_default(),
            features: ProtocolFeatures(raw.flags),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProtocolFeatures(u32);

impl ProtocolFeatures {
    pub const PROXY: Self = Self(anyconnect_sys::OC_PROTO_PROXY);
    pub const CSD: Self = Self(anyconnect_sys::OC_PROTO_CSD);
    pub const CERTIFICATE_AUTH: Self = Self(anyconnect_sys::OC_PROTO_AUTH_CERT);
    pub const OTP_AUTH: Self = Self(anyconnect_sys::OC_PROTO_AUTH_OTP);
    pub const SECURID_AUTH: Self = Self(anyconnect_sys::OC_PROTO_AUTH_STOKEN);
    pub const PERIODIC_TROJAN: Self = Self(anyconnect_sys::OC_PROTO_PERIODIC_TROJAN);
    pub const HIDDEN: Self = Self(anyconnect_sys::OC_PROTO_HIDDEN);
    pub const MULTIPLE_CERTIFICATE_AUTH: Self = Self(anyconnect_sys::OC_PROTO_AUTH_MCA);

    #[must_use]
    pub const fn bits(self) -> u32 {
        self.0
    }

    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

/// Native features compiled into the linked OpenConnect library.
///
/// Protocol feature flags describe what a VPN protocol can negotiate, while
/// this type reports whether optional local implementations such as SecurID or
/// PKCS#11 are actually present in this build.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BuildCapabilities {
    flags: u32,
    pub oath: OathSupport,
}

impl BuildCapabilities {
    const PKCS11: u32 = 1 << 0;
    const TPM_KEY_BLOB: u32 = 1 << 1;
    const TPM2_KEY_BLOB: u32 = 1 << 2;
    const SECURID: u32 = 1 << 3;
    const YUBI_OATH: u32 = 1 << 4;
    const SYSTEM_KEY: u32 = 1 << 5;

    pub(crate) fn detect() -> Self {
        // SAFETY: these process-wide queries take no pointers and do not
        // retain state supplied by the caller.
        unsafe {
            let mut flags = 0;
            if anyconnect_sys::openconnect_has_pkcs11_support() != 0 {
                flags |= Self::PKCS11;
            }
            if anyconnect_sys::openconnect_has_tss_blob_support() != 0 {
                flags |= Self::TPM_KEY_BLOB;
            }
            if anyconnect_sys::openconnect_has_tss2_blob_support() != 0 {
                flags |= Self::TPM2_KEY_BLOB;
            }
            if anyconnect_sys::openconnect_has_stoken_support() != 0 {
                flags |= Self::SECURID;
            }
            if anyconnect_sys::openconnect_has_yubioath_support() != 0 {
                flags |= Self::YUBI_OATH;
            }
            if anyconnect_sys::openconnect_has_system_key_support() != 0 {
                flags |= Self::SYSTEM_KEY;
            }
            Self {
                flags,
                oath: OathSupport::from_raw(anyconnect_sys::openconnect_has_oath_support()),
            }
        }
    }

    #[must_use]
    pub const fn has_pkcs11(self) -> bool {
        self.flags & Self::PKCS11 != 0
    }

    #[must_use]
    pub const fn has_tpm_key_blob(self) -> bool {
        self.flags & Self::TPM_KEY_BLOB != 0
    }

    #[must_use]
    pub const fn has_tpm2_key_blob(self) -> bool {
        self.flags & Self::TPM2_KEY_BLOB != 0
    }

    #[must_use]
    pub const fn has_securid(self) -> bool {
        self.flags & Self::SECURID != 0
    }

    #[must_use]
    pub const fn has_yubi_oath(self) -> bool {
        self.flags & Self::YUBI_OATH != 0
    }

    #[must_use]
    pub const fn has_system_key(self) -> bool {
        self.flags & Self::SYSTEM_KEY != 0
    }

    /// Returns whether the linked build can generate the requested token.
    #[must_use]
    pub const fn supports_token_mode(self, mode: TokenMode) -> bool {
        match mode {
            TokenMode::None | TokenMode::Oidc => true,
            TokenMode::SecurId => self.has_securid(),
            TokenMode::Totp | TokenMode::Hotp => !matches!(self.oath, OathSupport::Unavailable),
            TokenMode::YubiOath => self.has_yubi_oath(),
        }
    }
}

/// Implementation used for OATH TOTP/HOTP generation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OathSupport {
    Unavailable,
    ExternalLibrary,
    BuiltIn,
    Unknown(i32),
}

impl OathSupport {
    const fn from_raw(value: i32) -> Self {
        match value {
            0 => Self::Unavailable,
            1 => Self::ExternalLibrary,
            2 => Self::BuiltIn,
            value => Self::Unknown(value),
        }
    }
}

/// Maximum verbosity accepted by OpenConnect's progress logger.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum LogLevel {
    Error,
    #[default]
    Info,
    Debug,
    Trace,
}

impl LogLevel {
    pub(crate) const fn as_raw(self) -> i32 {
        match self {
            Self::Error => 0,
            Self::Info => 1,
            Self::Debug => 2,
            Self::Trace => 3,
        }
    }
}

/// Result returned by a mobile-friendly synchronous DNS resolver.
#[cfg(unix)]
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DnsResolution {
    /// Use these addresses, in preference order.
    Addresses(Vec<IpAddr>),
    /// Delegate this hostname to the operating-system resolver.
    System,
    /// Report that the hostname does not exist.
    NotFound,
    /// Report a resolver failure without falling back to the operating system.
    Failed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CompressionMode {
    None,
    Stateless,
    All,
}

impl CompressionMode {
    pub(crate) const fn as_raw(self) -> anyconnect_sys::oc_compression_mode_t {
        match self {
            Self::None => anyconnect_sys::oc_compression_mode_t_OC_COMPRESSION_MODE_NONE,
            Self::Stateless => anyconnect_sys::oc_compression_mode_t_OC_COMPRESSION_MODE_STATELESS,
            Self::All => anyconnect_sys::oc_compression_mode_t_OC_COMPRESSION_MODE_ALL,
        }
    }
}

/// Software-token implementation used to populate token form fields.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TokenMode {
    #[default]
    None,
    SecurId,
    Totp,
    Hotp,
    YubiOath,
    Oidc,
}

impl TokenMode {
    pub(crate) const fn as_raw(self) -> anyconnect_sys::oc_token_mode_t {
        match self {
            Self::None => anyconnect_sys::oc_token_mode_t_OC_TOKEN_MODE_NONE,
            Self::SecurId => anyconnect_sys::oc_token_mode_t_OC_TOKEN_MODE_STOKEN,
            Self::Totp => anyconnect_sys::oc_token_mode_t_OC_TOKEN_MODE_TOTP,
            Self::Hotp => anyconnect_sys::oc_token_mode_t_OC_TOKEN_MODE_HOTP,
            Self::YubiOath => anyconnect_sys::oc_token_mode_t_OC_TOKEN_MODE_YUBIOATH,
            Self::Oidc => anyconnect_sys::oc_token_mode_t_OC_TOKEN_MODE_OIDC,
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct NetworkConfig {
    pub address: Option<String>,
    pub netmask: Option<String>,
    pub address_v6: Option<String>,
    pub netmask_v6: Option<String>,
    pub dns: Vec<String>,
    pub nbns: Vec<String>,
    pub domain: Option<String>,
    pub proxy_pac: Option<String>,
    pub gateway: Option<String>,
    pub mtu: i32,
    pub split_dns: Vec<Route>,
    pub split_includes: Vec<Route>,
    pub split_excludes: Vec<Route>,
    pub cstp_options: Vec<VpnOption>,
    pub dtls_options: Vec<VpnOption>,
}

impl NetworkConfig {
    pub(crate) unsafe fn from_raw(
        info: &anyconnect_sys::oc_ip_info,
        cstp_options: *const anyconnect_sys::oc_vpn_option,
        dtls_options: *const anyconnect_sys::oc_vpn_option,
    ) -> Self {
        Self {
            // SAFETY: all fields are copied while the native snapshot is valid.
            address: unsafe { string_from_ptr(info.addr) },
            address_v6: unsafe { string_from_ptr(info.addr6) },
            netmask: unsafe { string_from_ptr(info.netmask) },
            netmask_v6: unsafe { string_from_ptr(info.netmask6) },
            dns: info
                .dns
                .iter()
                .filter_map(|value| unsafe { string_from_ptr(*value) })
                .collect(),
            nbns: info
                .nbns
                .iter()
                .filter_map(|value| unsafe { string_from_ptr(*value) })
                .collect(),
            domain: unsafe { string_from_ptr(info.domain) },
            proxy_pac: unsafe { string_from_ptr(info.proxy_pac) },
            gateway: unsafe { string_from_ptr(info.gateway_addr) },
            mtu: info.mtu,
            split_dns: unsafe { copy_routes(info.split_dns) },
            split_includes: unsafe { copy_routes(info.split_includes) },
            split_excludes: unsafe { copy_routes(info.split_excludes) },
            cstp_options: unsafe { copy_options(cstp_options) },
            dtls_options: unsafe { copy_options(dtls_options) },
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Route(pub String);

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct VpnOption {
    pub name: String,
    pub value: String,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Statistics {
    pub transmitted_packets: u64,
    pub transmitted_bytes: u64,
    pub received_packets: u64,
    pub received_bytes: u64,
}

impl From<&anyconnect_sys::oc_stats> for Statistics {
    fn from(stats: &anyconnect_sys::oc_stats) -> Self {
        Self {
            transmitted_packets: stats.tx_pkts,
            transmitted_bytes: stats.tx_bytes,
            received_packets: stats.rx_pkts,
            received_bytes: stats.rx_bytes,
        }
    }
}

unsafe fn copy_routes(mut route: *const anyconnect_sys::oc_split_include) -> Vec<Route> {
    let mut result = Vec::new();
    let mut visited = HashSet::new();
    while !route.is_null() && visited.insert(route as usize) && result.len() < 65_536 {
        // SAFETY: nodes are owned by the live OpenConnect network snapshot.
        let node = unsafe { &*route };
        if let Some(value) = unsafe { string_from_ptr(node.route) } {
            result.push(Route(value));
        }
        route = node.next;
    }
    result
}

unsafe fn copy_options(mut option: *const anyconnect_sys::oc_vpn_option) -> Vec<VpnOption> {
    let mut result = Vec::new();
    let mut visited = HashSet::new();
    while !option.is_null() && visited.insert(option as usize) && result.len() < 65_536 {
        // SAFETY: nodes are owned by the live OpenConnect network snapshot.
        let node = unsafe { &*option };
        result.push(VpnOption {
            name: unsafe { string_from_ptr(node.option) }.unwrap_or_default(),
            value: unsafe { string_from_ptr(node.value) }.unwrap_or_default(),
        });
        option = node.next;
    }
    result
}
