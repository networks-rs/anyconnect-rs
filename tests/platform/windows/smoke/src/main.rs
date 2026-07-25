fn main() {
    assert_eq!(anyconnect::version(), "v9.20");

    let protocols = anyconnect::supported_protocols().expect("query supported protocols");
    assert!(
        protocols
            .iter()
            .any(|protocol| protocol.name == "anyconnect")
    );

    let client = anyconnect::Client::builder()
        .url("https://vpn.example.test:4443/group")
        .build()
        .expect("construct client");
    assert_eq!(client.protocol().as_deref(), Some("anyconnect"));
    assert_eq!(client.dns_name().as_deref(), Some("vpn.example.test"));
    assert_eq!(client.port(), 4443);

    println!("anyconnect-rs Windows smoke: PASS");
}
