use crate::DnsResolution;

#[cfg(feature = "rust-dns")]
use std::{error, fmt, io, net::IpAddr};

/// Synchronous DNS interface used by OpenConnect's resolver callback.
///
/// Applications may implement this trait with platform VPN APIs. Closures with
/// the same signature implement it automatically.
pub trait DnsResolver: Send + 'static {
    fn resolve(&mut self, hostname: &str) -> DnsResolution;
}

impl<F> DnsResolver for F
where
    F: for<'hostname> FnMut(&'hostname str) -> DnsResolution + Send + 'static,
{
    fn resolve(&mut self, hostname: &str) -> DnsResolution {
        self(hostname)
    }
}

/// Failure to construct the Rust DNS resolver.
#[cfg(feature = "rust-dns")]
#[derive(Debug)]
pub enum DnsResolverError {
    Runtime(io::Error),
    Configuration(hickory_resolver::ResolveError),
    NoNameServers,
}

#[cfg(feature = "rust-dns")]
impl fmt::Display for DnsResolverError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Runtime(error) => write!(formatter, "failed to create DNS runtime: {error}"),
            Self::Configuration(error) => {
                write!(formatter, "failed to read DNS configuration: {error}")
            }
            Self::NoNameServers => formatter.write_str("at least one DNS server is required"),
        }
    }
}

#[cfg(feature = "rust-dns")]
impl error::Error for DnsResolverError {
    fn source(&self) -> Option<&(dyn error::Error + 'static)> {
        match self {
            Self::Runtime(error) => Some(error),
            Self::Configuration(error) => Some(error),
            Self::NoNameServers => None,
        }
    }
}

/// Hickory-based synchronous resolver for the blocking OpenConnect API.
///
/// The resolver owns a current-thread Tokio runtime. It performs DNS protocol
/// handling and caching in Rust, then returns owned IP addresses to the native
/// callback boundary.
#[cfg(feature = "rust-dns")]
pub struct HickoryDnsResolver {
    runtime: tokio::runtime::Runtime,
    resolver: hickory_resolver::TokioResolver,
}

#[cfg(feature = "rust-dns")]
impl HickoryDnsResolver {
    /// Uses the host resolver configuration (`resolv.conf` on Unix).
    ///
    /// Mobile VPN services that receive network-specific DNS servers from the
    /// platform should prefer [`Self::from_nameservers`].
    pub fn from_system_config() -> Result<Self, DnsResolverError> {
        let runtime = dns_runtime()?;
        let resolver = hickory_resolver::TokioResolver::builder_tokio()
            .map_err(DnsResolverError::Configuration)?
            .build();
        Ok(Self { runtime, resolver })
    }

    /// Uses explicit UDP/TCP DNS servers on `port`.
    ///
    /// This is suitable for DNS server addresses supplied by Android,
    /// OpenHarmony, or another VPN service API.
    pub fn from_nameservers(nameservers: &[IpAddr], port: u16) -> Result<Self, DnsResolverError> {
        if nameservers.is_empty() {
            return Err(DnsResolverError::NoNameServers);
        }
        let runtime = dns_runtime()?;
        let upstreams = hickory_resolver::config::NameServerConfigGroup::from_ips_clear(
            nameservers,
            port,
            true,
        );
        let config =
            hickory_resolver::config::ResolverConfig::from_parts(None, Vec::new(), upstreams);
        let resolver = hickory_resolver::Resolver::builder_with_config(
            config,
            hickory_resolver::name_server::TokioConnectionProvider::default(),
        )
        .build();
        Ok(Self { runtime, resolver })
    }
}

#[cfg(feature = "rust-dns")]
impl DnsResolver for HickoryDnsResolver {
    fn resolve(&mut self, hostname: &str) -> DnsResolution {
        match self.runtime.block_on(self.resolver.lookup_ip(hostname)) {
            Ok(addresses) => {
                let addresses = addresses.iter().collect::<Vec<_>>();
                if addresses.is_empty() {
                    DnsResolution::NotFound
                } else {
                    DnsResolution::Addresses(addresses)
                }
            }
            Err(error) if is_not_found(&error) => DnsResolution::NotFound,
            // Never leak a failed Rust lookup to the platform resolver.
            // Applications that want fallback can return `System` from their
            // own `DnsResolver` implementation.
            Err(_) => DnsResolution::Failed,
        }
    }
}

#[cfg(feature = "rust-dns")]
fn is_not_found(error: &hickory_resolver::ResolveError) -> bool {
    use hickory_resolver::proto::{ProtoError, ProtoErrorKind, op::ResponseCode};

    matches!(
        error.proto().map(ProtoError::kind),
        Some(ProtoErrorKind::NoRecordsFound {
            response_code: ResponseCode::NXDomain | ResponseCode::NoError,
            ..
        })
    )
}

#[cfg(feature = "rust-dns")]
fn dns_runtime() -> Result<tokio::runtime::Runtime, DnsResolverError> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(DnsResolverError::Runtime)
}

#[cfg(all(test, feature = "rust-dns"))]
mod tests {
    use std::net::{IpAddr, Ipv4Addr};

    use super::{DnsResolver, DnsResolverError, HickoryDnsResolver};
    use crate::DnsResolution;

    #[test]
    fn requires_an_explicit_nameserver() {
        assert!(matches!(
            HickoryDnsResolver::from_nameservers(&[], 53),
            Err(DnsResolverError::NoNameServers)
        ));
    }

    #[test]
    fn resolves_hosts_entries_without_native_dns() {
        let mut resolver =
            HickoryDnsResolver::from_nameservers(&[IpAddr::V4(Ipv4Addr::LOCALHOST)], 9)
                .expect("create Hickory resolver");
        let resolution = resolver.resolve("localhost");
        assert!(matches!(
            resolution,
            DnsResolution::Addresses(addresses) if addresses.contains(&IpAddr::V4(Ipv4Addr::LOCALHOST))
        ));
    }

    #[test]
    fn resolves_through_a_rust_dns_server() {
        use std::{
            net::UdpSocket,
            thread,
            time::{Duration, Instant},
        };

        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind DNS test server");
        socket
            .set_read_timeout(Some(Duration::from_millis(500)))
            .expect("set DNS timeout");
        let server = socket.local_addr().expect("DNS server address");
        let dns_thread = thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(2);
            let mut answered_ipv4 = false;
            while Instant::now() < deadline {
                let mut query = [0_u8; 512];
                let Ok((length, peer)) = socket.recv_from(&mut query) else {
                    break;
                };
                let Some(question_end) = dns_question_end(&query[..length]) else {
                    continue;
                };
                let query_type =
                    u16::from_be_bytes([query[question_end - 4], query[question_end - 3]]);
                let ipv4 = query_type == 1;
                let response = dns_response(&query[..length], question_end, ipv4);
                socket.send_to(&response, peer).expect("send DNS response");
                answered_ipv4 |= ipv4;
                if answered_ipv4 {
                    break;
                }
            }
            answered_ipv4
        });

        let mut resolver = HickoryDnsResolver::from_nameservers(&[server.ip()], server.port())
            .expect("create Hickory resolver");
        let resolution = resolver.resolve("vpn.rust.test");
        assert!(matches!(
            resolution,
            DnsResolution::Addresses(addresses)
                if addresses == [IpAddr::V4(Ipv4Addr::new(192, 0, 2, 42))]
        ));
        assert!(dns_thread.join().expect("DNS test server panicked"));
    }

    #[test]
    fn rust_dns_failure_does_not_request_system_fallback() {
        use std::{
            net::UdpSocket,
            thread,
            time::{Duration, Instant},
        };

        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind DNS test server");
        socket
            .set_read_timeout(Some(Duration::from_millis(250)))
            .expect("set DNS timeout");
        let server = socket.local_addr().expect("DNS server address");
        let dns_thread = thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(2);
            let mut queries = 0;
            while Instant::now() < deadline {
                let mut query = [0_u8; 512];
                let Ok((length, peer)) = socket.recv_from(&mut query) else {
                    break;
                };
                let Some(question_end) = dns_question_end(&query[..length]) else {
                    continue;
                };
                let response = dns_failure_response(&query[..length], question_end);
                socket.send_to(&response, peer).expect("send DNS failure");
                queries += 1;
            }
            queries
        });

        let mut resolver = HickoryDnsResolver::from_nameservers(&[server.ip()], server.port())
            .expect("create Hickory resolver");
        assert_eq!(
            resolver.resolve("vpn.failure.rust.test"),
            DnsResolution::Failed
        );
        assert!(dns_thread.join().expect("DNS test server panicked") > 0);
    }

    fn dns_question_end(query: &[u8]) -> Option<usize> {
        let mut cursor = 12;
        loop {
            let length = usize::from(*query.get(cursor)?);
            cursor += 1;
            if length == 0 {
                break;
            }
            cursor = cursor.checked_add(length)?;
            query.get(cursor)?;
        }
        let end = cursor.checked_add(4)?;
        query.get(..end)?;
        Some(end)
    }

    fn dns_response(query: &[u8], question_end: usize, ipv4: bool) -> Vec<u8> {
        let mut response = Vec::with_capacity(question_end + 16);
        response.extend_from_slice(&query[..2]);
        response.extend_from_slice(&[0x81, 0x80]);
        response.extend_from_slice(&[0, 1]);
        response.extend_from_slice(&[0, u8::from(ipv4)]);
        response.extend_from_slice(&[0, 0, 0, 0]);
        response.extend_from_slice(&query[12..question_end]);
        if ipv4 {
            response.extend_from_slice(&[
                0xc0, 0x0c, // compressed owner name
                0, 1, // A
                0, 1, // IN
                0, 0, 0, 60, // TTL
                0, 4, // RDATA length
                192, 0, 2, 42,
            ]);
        }
        response
    }

    fn dns_failure_response(query: &[u8], question_end: usize) -> Vec<u8> {
        let mut response = Vec::with_capacity(question_end);
        response.extend_from_slice(&query[..2]);
        response.extend_from_slice(&[0x81, 0x82]); // response, recursion available, SERVFAIL
        response.extend_from_slice(&[0, 1]);
        response.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
        response.extend_from_slice(&query[12..question_end]);
        response
    }
}
