use std::{
    io::{ErrorKind, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

#[cfg(unix)]
use std::{os::fd::AsFd, os::unix::net::UnixStream};

use anyconnect::{Client, Command, ConfigWriteResult};
use rcgen::{CertifiedKey, generate_simple_self_signed};
use rustls::{ServerConfig, ServerConnection, StreamOwned, pki_types::PrivatePkcs8KeyDer};

const SAMPLE_PROFILE_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<AnyConnectProfile xmlns="http://schemas.xmlsoap.org/encoding/">
  <ServerList>
    <HostEntry>
      <HostName>Corp Primary</HostName>
      <HostAddress>vpn-primary.example.test</HostAddress>
    </HostEntry>
    <HostEntry>
      <HostName>Corp DR</HostName>
      <HostAddress>vpn-dr.example.test:8443</HostAddress>
      <UserGroup>engineering</UserGroup>
    </HostEntry>
  </ServerList>
</AnyConnectProfile>
"#;

fn sha1_hex(data: &[u8]) -> String {
    let mut state: [u32; 5] = [
        0x6745_2301,
        0xefcd_ab89,
        0x98ba_dcfe,
        0x1032_5476,
        0xc3d2_e1f0,
    ];
    let mut padded = data.to_vec();
    let bit_len = (data.len() as u64) * 8;
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.chunks_exact(64) {
        let mut schedule = [0_u32; 80];
        for (index, word) in chunk.chunks_exact(4).enumerate() {
            schedule[index] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for index in 16..80 {
            schedule[index] = (schedule[index - 3]
                ^ schedule[index - 8]
                ^ schedule[index - 14]
                ^ schedule[index - 16])
                .rotate_left(1);
        }
        let [mut r0, mut r1, mut r2, mut r3, mut r4] = state;
        for (index, &word) in schedule.iter().enumerate() {
            let (mix, constant) = match index {
                0..=19 => ((r1 & r2) | ((!r1) & r3), 0x5a82_7999_u32),
                20..=39 => (r1 ^ r2 ^ r3, 0x6ed9_eba1_u32),
                40..=59 => ((r1 & r2) | (r1 & r3) | (r2 & r3), 0x8f1b_bcdc_u32),
                _ => (r1 ^ r2 ^ r3, 0xca62_c1d6_u32),
            };
            let next = r0
                .rotate_left(5)
                .wrapping_add(mix)
                .wrapping_add(r4)
                .wrapping_add(constant)
                .wrapping_add(word);
            r4 = r3;
            r3 = r2;
            r2 = r1.rotate_left(30);
            r1 = r0;
            r0 = next;
        }
        state[0] = state[0].wrapping_add(r0);
        state[1] = state[1].wrapping_add(r1);
        state[2] = state[2].wrapping_add(r2);
        state[3] = state[3].wrapping_add(r3);
        state[4] = state[4].wrapping_add(r4);
    }

    format!(
        "{:08x}{:08x}{:08x}{:08x}{:08x}",
        state[0], state[1], state[2], state[3], state[4]
    )
}

fn tls_server_config() -> Arc<ServerConfig> {
    let CertifiedKey { cert, signing_key } =
        generate_simple_self_signed(["localhost".to_owned()]).expect("generate self-signed cert");
    let config = ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(
            vec![cert.der().clone()],
            PrivatePkcs8KeyDer::from(signing_key.serialize_der()).into(),
        )
        .expect("build rustls server config");
    Arc::new(config)
}

fn accept_tls(
    listener: &TcpListener,
    tls: &Arc<ServerConfig>,
    deadline: Instant,
    label: &str,
) -> StreamOwned<ServerConnection, TcpStream> {
    loop {
        assert!(Instant::now() < deadline, "timed out waiting for {label}");
        let (tcp, _) = match listener.accept() {
            Ok(pair) => pair,
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(5));
                continue;
            }
            Err(error) => panic!("accept failed: {error}"),
        };
        tcp.set_nonblocking(false).expect("blocking tcp");
        tcp.set_read_timeout(Some(Duration::from_secs(5)))
            .expect("read timeout");
        tcp.set_write_timeout(Some(Duration::from_secs(5)))
            .expect("write timeout");
        let conn = ServerConnection::new(Arc::clone(tls)).expect("tls server conn");
        let mut stream = StreamOwned::new(conn, tcp);
        while stream.conn.is_handshaking() {
            stream
                .conn
                .complete_io(&mut stream.sock)
                .expect("tls handshake");
        }
        return stream;
    }
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn read_http_request(
    stream: &mut impl Read,
    buffered: &mut Vec<u8>,
) -> std::io::Result<Option<(String, String)>> {
    loop {
        if let Some(header_end) = find_bytes(buffered, b"\r\n\r\n") {
            let headers = String::from_utf8_lossy(&buffered[..header_end]).into_owned();
            let content_length = headers
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse::<usize>().ok())
                        .flatten()
                })
                .unwrap_or_default();
            let body_start = header_end + 4;
            let request_end = body_start + content_length;
            if buffered.len() >= request_end {
                let body = String::from_utf8_lossy(&buffered[body_start..request_end]).into_owned();
                buffered.drain(..request_end);
                return Ok(Some((headers, body)));
            }
        }

        let mut chunk = [0_u8; 4096];
        let read = stream.read(&mut chunk)?;
        if read == 0 {
            return Ok(None);
        }
        buffered.extend_from_slice(&chunk[..read]);
    }
}

fn spawn_profile_server(
    profile_sha1: String,
    recorded_request_lines: Arc<Mutex<Vec<String>>>,
) -> (SocketAddr, thread::JoinHandle<()>) {
    let tls = tls_server_config();
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind listener");
    listener
        .set_nonblocking(true)
        .expect("set nonblocking listener");
    let address = listener.local_addr().expect("listener address");
    let handle = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut total = 0usize;
        while total < 3 {
            let mut stream = accept_tls(&listener, &tls, deadline, "profile request");
            let mut buffered = Vec::new();
            while total < 3 {
                let Some((headers, _)) =
                    read_http_request(&mut stream, &mut buffered).unwrap_or(None)
                else {
                    break;
                };
                let request_line = headers.lines().next().unwrap_or_default().to_owned();
                recorded_request_lines
                    .lock()
                    .expect("record lock")
                    .push(request_line.clone());
                total += 1;

                let response_body = if request_line.starts_with("POST ") {
                    format!(
                        r#"<?xml version="1.0" encoding="UTF-8"?>
<config-auth client="vpn" type="complete" aggregate-auth-version="2">
  <session-token>profile-test-cookie</session-token>
  <auth id="success"/>
  <config>
    <vpn-profile-manifest>
      <vpn rev="1.0">
        <file type="profile" service-type="user">
          <uri>/CACHE/stc/profiles/corp.xml</uri>
          <hash type="sha1">{profile_sha1}</hash>
        </file>
      </vpn>
    </vpn-profile-manifest>
  </config>
</config-auth>"#
                    )
                } else {
                    assert_eq!(
                        request_line, "GET /CACHE/stc/profiles/corp.xml HTTP/1.1",
                        "unexpected profile request line"
                    );
                    SAMPLE_PROFILE_XML.to_owned()
                };

                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: application/xml\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n{}",
                    response_body.len(),
                    response_body
                )
                .expect("write response");
                stream.flush().expect("flush response");
            }
        }
    });
    (address, handle)
}

#[test]
fn xml_profile_downloads_over_non_443_port_and_honors_cached_sha1() {
    let profile_sha1 = sha1_hex(SAMPLE_PROFILE_XML.as_bytes());
    let recorded_request_lines = Arc::new(Mutex::new(Vec::<String>::new()));
    let (address, server_thread) =
        spawn_profile_server(profile_sha1.clone(), Arc::clone(&recorded_request_lines));
    assert_ne!(address.port(), 443);

    let url = format!("https://{address}/auth");
    let received_xml = Arc::new(Mutex::new(Vec::<Vec<u8>>::new()));
    let cb_received = Arc::clone(&received_xml);
    let mut client = Client::builder()
        .url(&url)
        .certificate_validator(|_| true)
        .config_handler(move |bytes| {
            cb_received
                .lock()
                .expect("config lock")
                .push(bytes.to_vec());
            ConfigWriteResult::Accepted
        })
        .build()
        .expect("build client");
    client.obtain_cookie().expect("obtain cookie with profile");
    drop(client);

    {
        let downloaded = received_xml.lock().expect("config lock");
        assert_eq!(downloaded.len(), 1);
        assert_eq!(downloaded[0], SAMPLE_PROFILE_XML.as_bytes());
    }

    let second_received = Arc::new(Mutex::new(Vec::<Vec<u8>>::new()));
    let cb_second = Arc::clone(&second_received);
    let mut second_client = Client::builder()
        .url(&url)
        .certificate_validator(|_| true)
        .config_handler(move |bytes| {
            cb_second.lock().expect("config lock").push(bytes.to_vec());
            ConfigWriteResult::Accepted
        })
        .build()
        .expect("build second client");
    second_client
        .set_xml_config_sha1(&profile_sha1)
        .expect("set cached xml sha1");
    second_client
        .obtain_cookie()
        .expect("obtain cookie with cached profile sha1");
    drop(second_client);

    server_thread.join().expect("server thread finished");
    assert!(second_received.lock().expect("config lock").is_empty());

    let lines = recorded_request_lines.lock().expect("record lock");
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[1], "GET /CACHE/stc/profiles/corp.xml HTTP/1.1");
}

#[cfg(unix)]
fn spawn_cstp_reconnect_server() -> (SocketAddr, thread::JoinHandle<()>) {
    let tls = tls_server_config();
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind listener");
    listener
        .set_nonblocking(true)
        .expect("set nonblocking listener");
    let address = listener.local_addr().expect("listener address");
    let cstp_sessions = Arc::new(AtomicUsize::new(0));
    let handle = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(15);
        while cstp_sessions.load(Ordering::SeqCst) < 3 {
            let mut stream = accept_tls(&listener, &tls, deadline, "CSTP session");
            let mut buffered = Vec::new();
            let Some((headers, _)) = read_http_request(&mut stream, &mut buffered).unwrap_or(None)
            else {
                continue;
            };
            let request_line = headers.lines().next().unwrap_or_default();
            assert!(
                request_line.starts_with("CONNECT /CSCOSSLC/tunnel "),
                "unexpected CSTP request line: {request_line}"
            );

            let session_no = cstp_sessions.fetch_add(1, Ordering::SeqCst) + 1;
            write!(
                stream,
                "HTTP/1.1 200 CONNECTED\r\n\
                 X-CSTP-Version: 1\r\n\
                 X-CSTP-Address: 10.77.0.2\r\n\
                 X-CSTP-Netmask: 255.255.255.0\r\n\
                 X-CSTP-MTU: 1400\r\n\
                 X-CSTP-DPD: 30\r\n\
                 X-CSTP-Keepalive: 30\r\n\r\n"
            )
            .expect("write CSTP 200 CONNECTED");
            stream.flush().expect("flush CSTP 200 CONNECTED");

            if session_no == 1 {
                thread::sleep(Duration::from_millis(120));
                drop(stream);
            } else {
                let mut sink = [0_u8; 256];
                let _ = stream.read(&mut sink);
            }
        }
    });
    (address, handle)
}

#[cfg(unix)]
#[test]
fn reconnecting_and_reconnected_handlers_fire_on_drop_and_pause_resume() {
    let (address, server_thread) = spawn_cstp_reconnect_server();

    let events = Arc::new(Mutex::new(Vec::<&'static str>::new()));
    let events_reconnecting = Arc::clone(&events);
    let events_reconnected = Arc::clone(&events);

    let mut client = Client::builder()
        .url(format!("https://{address}"))
        .certificate_validator(|_| true)
        .reconnecting_handler(move || {
            events_reconnecting
                .lock()
                .expect("events lock")
                .push("reconnecting");
        })
        .reconnected_handler(move || {
            events_reconnected
                .lock()
                .expect("events lock")
                .push("reconnected");
        })
        .build()
        .expect("build CSTP client");
    client.disable_dtls().expect("disable dtls");
    client
        .set_cookie("reconnect-test-cookie")
        .expect("set cookie");
    client.make_cstp_connection().expect("initial CSTP connect");

    let (_peer_tun, platform_tun) = UnixStream::pair().expect("tun pair");
    client
        .setup_tun_fd_borrowed(platform_tun.as_fd())
        .expect("attach borrowed tun");
    let command = client.command_handle().expect("command handle");

    let worker = thread::spawn(move || {
        client
            .run_mainloop(10, 1)
            .expect("first mainloop paused cleanly");
        let _ = client.run_mainloop(10, 1);
    });

    let deadline = Instant::now() + Duration::from_secs(10);
    while events.lock().expect("events lock").len() < 2 {
        assert!(Instant::now() < deadline, "timed out waiting for reconnect");
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        *events.lock().expect("events lock"),
        vec!["reconnecting", "reconnected"]
    );

    command.send(Command::Pause).expect("send Pause");
    let deadline = Instant::now() + Duration::from_secs(10);
    while events.lock().expect("events lock").len() < 4 {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for resume reconnect: {:?}",
            *events.lock().expect("events lock")
        );
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        *events.lock().expect("events lock"),
        vec!["reconnecting", "reconnected", "reconnecting", "reconnected"]
    );

    command.send(Command::Cancel).expect("send Cancel");
    worker.join().expect("worker joined");
    server_thread.join().expect("server joined");
}
