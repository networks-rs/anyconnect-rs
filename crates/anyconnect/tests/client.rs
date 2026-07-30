use std::time::Duration;

use anyconnect::{Client, LogLevel};

#[cfg(unix)]
use std::{
    os::fd::{AsFd, AsRawFd},
    os::unix::net::UnixStream,
};

#[test]
fn client_uses_anyconnect_protocol() {
    let client = Client::builder().build().unwrap();
    assert_eq!(client.protocol().as_deref(), Some("anyconnect"));
}

#[test]
fn url_is_parsed_without_connecting() {
    let client = Client::builder()
        .url("https://vpn.example.test:4443/group")
        .build()
        .unwrap();
    assert_eq!(client.dns_name().as_deref(), Some("vpn.example.test"));
    assert_eq!(client.port(), 4443);
}

#[test]
fn interior_nul_is_rejected() {
    assert!(
        Client::builder()
            .url("https://vpn.example.test/\0")
            .build()
            .is_err()
    );
}

#[test]
fn mobile_and_tunnel_controls_are_safe_before_connecting() {
    let mut client = Client::builder()
        .url("https://vpn.example.test:4443/original")
        .build()
        .unwrap();

    assert_eq!(client.url_path().as_deref(), Some("original"));
    client.set_url_path(Some("mobile/group")).unwrap();
    assert_eq!(client.url_path().as_deref(), Some("mobile/group"));
    client.set_hostname(Some("gateway.example.test")).unwrap();
    assert_eq!(client.dns_name().as_deref(), Some("gateway.example.test"));
    client.set_sni(Some("tls.example.test")).unwrap();
    client.set_local_name(Some("mobile-client")).unwrap();
    client
        .set_mobile_info("OpenHarmony 6", "phone", "privacy-scoped-id")
        .unwrap();
    client.set_exact_user_agent("mobile-vpn/1").unwrap();
    client.set_client_version("1.0.0").unwrap();
    client.set_auth_group(Some("duanxin")).unwrap();
    client.set_external_auth_allowed(false);
    client.set_auth_group(None).unwrap();

    client.set_log_level(LogLevel::Trace);
    client.set_xml_post(true);
    client
        .set_xml_config_sha1("0123456789abcdef0123456789abcdef01234567")
        .unwrap();
    client.clear_xml_config_sha1();
    assert!(client.set_xml_config_sha1("not-a-sha1").is_err());

    client.set_requested_mtu(Some(1_280)).unwrap();
    client
        .set_dpd_minimum(Some(Duration::from_secs(30)))
        .unwrap();
    client.set_perfect_forward_secrecy(true);
    client.set_pass_tos(true);
    client
        .set_certificate_expiry_warning(Duration::from_secs(7 * 24 * 60 * 60))
        .unwrap();

    assert!(client.interface_name().is_none());
    assert!(client.idle_timeout().is_none());
    assert!(client.authentication_expiration().is_none());
    assert!(client.cstp_compression().is_none());
    assert!(client.dtls_compression().is_none());
}

#[test]
fn openharmony_is_an_accepted_reported_os() {
    let mut client = Client::builder().build().unwrap();

    client.set_reported_os("OpenHarmony").unwrap();
    assert!(client.set_reported_os("unsupported-platform").is_err());
}

#[cfg(unix)]
#[test]
fn borrowed_tun_descriptor_keeps_platform_owner_alive() {
    let (_peer, platform_tun) = UnixStream::pair().unwrap();
    let platform_fd = platform_tun.as_raw_fd();

    {
        let mut client = Client::builder().build().unwrap();
        client.setup_tun_fd_borrowed(platform_tun.as_fd()).unwrap();
    }

    // Dropping Client closes only its duplicate. The platform-owned
    // descriptor must remain valid for VpnConnection's independent lifetime.
    assert!(unsafe { libc::fcntl(platform_fd, libc::F_GETFD) } >= 0);
}
