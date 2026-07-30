use std::{
    fs,
    io::{ErrorKind, Read, Write},
    net::{IpAddr, Ipv4Addr, TcpListener},
    path::PathBuf,
    process,
    sync::{Arc, Mutex, MutexGuard, OnceLock},
    thread,
    time::{Duration, Instant},
};

use anyconnect::{
    AuthFormResult, Client, DnsResolution, FormOptionKind, TokenLockResult, TokenMode,
};
use rcgen::{
    BasicConstraints, CertificateParams, CertifiedKey, DistinguishedName, DnType,
    ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair, KeyUsagePurpose, generate_simple_self_signed,
};
use rustls::{
    RootCertStore, ServerConfig, ServerConnection, StreamOwned,
    pki_types::{CertificateDer, PrivatePkcs8KeyDer},
    server::WebPkiClientVerifier,
};

const RFC_4226_SECRET: &str = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";

fn serialize_openconnect() -> MutexGuard<'static, ()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
        .lock()
        .expect("OpenConnect E2E lock")
}

struct HttpResponse {
    body: String,
}

struct TestServer {
    url: String,
    thread: thread::JoinHandle<Result<Vec<String>, String>>,
}

impl TestServer {
    fn finish(self) -> Vec<String> {
        self.thread
            .join()
            .expect("TLS test server panicked")
            .expect("TLS test server failed")
    }
}

struct TestCertificateFiles {
    directory: PathBuf,
    ca_der: CertificateDer<'static>,
}

impl TestCertificateFiles {
    fn create() -> Result<Self, String> {
        let directory =
            std::env::temp_dir().join(format!("anyconnect-rs-certificates-{}", process::id()));
        if directory.exists() {
            fs::remove_dir_all(&directory).map_err(|error| error.to_string())?;
        }
        fs::create_dir_all(&directory).map_err(|error| error.to_string())?;

        let ca_key = KeyPair::generate().map_err(|error| error.to_string())?;
        let mut ca_params =
            CertificateParams::new(Vec::<String>::new()).map_err(|error| error.to_string())?;
        ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        ca_params.key_usages = vec![
            KeyUsagePurpose::DigitalSignature,
            KeyUsagePurpose::KeyCertSign,
            KeyUsagePurpose::CrlSign,
        ];
        ca_params
            .distinguished_name
            .push(DnType::CommonName, "anyconnect-rs test CA");
        let ca = ca_params
            .self_signed(&ca_key)
            .map_err(|error| error.to_string())?;
        let issuer = Issuer::new(ca_params, ca_key);

        write_client_certificate(&directory, "primary", "primary client", &issuer)?;
        write_client_certificate(&directory, "secondary", "secondary client", &issuer)?;

        Ok(Self {
            directory,
            ca_der: ca.der().clone(),
        })
    }

    fn path(&self, name: &str) -> PathBuf {
        self.directory.join(name)
    }
}

fn write_client_certificate(
    directory: &std::path::Path,
    filename: &str,
    common_name: &str,
    issuer: &Issuer<'_, KeyPair>,
) -> Result<(), String> {
    let key = KeyPair::generate().map_err(|error| error.to_string())?;
    let mut distinguished_name = DistinguishedName::new();
    distinguished_name.push(DnType::CommonName, common_name);
    let mut params =
        CertificateParams::new(Vec::<String>::new()).map_err(|error| error.to_string())?;
    params.distinguished_name = distinguished_name;
    params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ClientAuth];
    let certificate = params
        .signed_by(&key, issuer)
        .map_err(|error| error.to_string())?;

    fs::write(
        directory.join(format!("{filename}-cert.pem")),
        certificate.pem(),
    )
    .map_err(|error| error.to_string())?;
    fs::write(
        directory.join(format!("{filename}-key.pem")),
        key.serialize_pem(),
    )
    .map_err(|error| error.to_string())
}

impl Drop for TestCertificateFiles {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

fn spawn_server(
    expected_requests: usize,
    client_ca: Option<CertificateDer<'static>>,
    handler: impl FnMut(usize, &str, bool) -> Result<HttpResponse, String> + Send + 'static,
) -> Result<TestServer, String> {
    let CertifiedKey { cert, signing_key } =
        generate_simple_self_signed(["localhost".to_owned()]).map_err(|error| error.to_string())?;
    let server_certificates = vec![cert.der().clone()];
    let server_key = PrivatePkcs8KeyDer::from(signing_key.serialize_der()).into();
    let tls = if let Some(client_ca) = client_ca {
        let mut roots = RootCertStore::empty();
        roots.add(client_ca).map_err(|error| error.to_string())?;
        let verifier = WebPkiClientVerifier::builder(Arc::new(roots))
            .build()
            .map_err(|error| error.to_string())?;
        ServerConfig::builder()
            .with_client_cert_verifier(verifier)
            .with_single_cert(server_certificates, server_key)
            .map_err(|error| error.to_string())?
    } else {
        ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(server_certificates, server_key)
            .map_err(|error| error.to_string())?
    };
    spawn_server_with_config(expected_requests, Arc::new(tls), handler)
}

fn spawn_server_with_config(
    expected_requests: usize,
    tls: Arc<ServerConfig>,
    mut handler: impl FnMut(usize, &str, bool) -> Result<HttpResponse, String> + Send + 'static,
) -> Result<TestServer, String> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|error| error.to_string())?;
    listener
        .set_nonblocking(true)
        .map_err(|error| error.to_string())?;
    let address = listener.local_addr().map_err(|error| error.to_string())?;
    let server_thread = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut requests = Vec::with_capacity(expected_requests);
        while requests.len() < expected_requests {
            if Instant::now() >= deadline {
                return Err(format!(
                    "timed out after receiving {} of {expected_requests} requests",
                    requests.len()
                ));
            }
            let (tcp, _) = match listener.accept() {
                Ok(connection) => connection,
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(5));
                    continue;
                }
                Err(error) => return Err(error.to_string()),
            };
            tcp.set_nonblocking(false)
                .map_err(|error| error.to_string())?;
            tcp.set_read_timeout(Some(Duration::from_secs(5)))
                .map_err(|error| error.to_string())?;
            tcp.set_write_timeout(Some(Duration::from_secs(5)))
                .map_err(|error| error.to_string())?;
            let connection = ServerConnection::new(Arc::clone(&tls))
                .map_err(|error| format!("TLS connection failed: {error}"))?;
            let mut stream = StreamOwned::new(connection, tcp);
            while stream.conn.is_handshaking() {
                stream
                    .conn
                    .complete_io(&mut stream.sock)
                    .map_err(|error| format!("TLS accept failed: {error}"))?;
            }
            let has_peer_certificate = stream
                .conn
                .peer_certificates()
                .is_some_and(|certificates| !certificates.is_empty());
            let mut buffered = Vec::new();
            while requests.len() < expected_requests {
                let body = match read_request(&mut stream, &mut buffered) {
                    Ok(Some(body)) => body,
                    Ok(None) => break,
                    Err(error)
                        if matches!(
                            error.kind(),
                            ErrorKind::UnexpectedEof
                                | ErrorKind::ConnectionReset
                                | ErrorKind::BrokenPipe
                        ) =>
                    {
                        break;
                    }
                    Err(error) => return Err(format!("read request failed: {error}")),
                };
                let index = requests.len();
                let response = handler(index, &body, has_peer_certificate)?;
                requests.push(body);
                write_response(&mut stream, &response.body)
                    .map_err(|error| format!("write response failed: {error}"))?;
            }
        }
        Ok(requests)
    });

    Ok(TestServer {
        url: format!("https://{address}/auth"),
        thread: server_thread,
    })
}

fn read_request(stream: &mut impl Read, buffered: &mut Vec<u8>) -> std::io::Result<Option<String>> {
    loop {
        if let Some(header_end) = find_bytes(buffered, b"\r\n\r\n") {
            let body_start = header_end + 4;
            let headers = String::from_utf8_lossy(&buffered[..header_end]);
            let content_length = headers
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse::<usize>().ok())
                        .flatten()
                })
                .unwrap_or_default();
            let request_end = body_start + content_length;
            if buffered.len() >= request_end {
                let body = String::from_utf8(buffered[body_start..request_end].to_vec())
                    .map_err(|error| std::io::Error::new(ErrorKind::InvalidData, error))?;
                buffered.drain(..request_end);
                return Ok(Some(body));
            }
        }

        let mut chunk = [0_u8; 8 * 1024];
        let read = stream.read(&mut chunk)?;
        if read == 0 {
            if buffered.is_empty() {
                return Ok(None);
            }
            return Err(std::io::Error::new(
                ErrorKind::UnexpectedEof,
                "truncated HTTP request",
            ));
        }
        buffered.extend_from_slice(&chunk[..read]);
    }
}

fn write_response(stream: &mut impl Write, body: &str) -> std::io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: application/xml\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n{body}",
        body.len()
    )?;
    stream.flush()
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn require(body: &str, value: &str) -> Result<(), String> {
    if body.contains(value) {
        Ok(())
    } else {
        Err(format!("request did not contain {value:?}:\n{body}"))
    }
}

fn require_absent(body: &str, value: &str) -> Result<(), String> {
    if body.contains(value) {
        Err(format!("request unexpectedly contained {value:?}:\n{body}"))
    } else {
        Ok(())
    }
}

fn element_text<'a>(body: &'a str, name: &str) -> Option<&'a str> {
    let opening = format!("<{name}>");
    let closing = format!("</{name}>");
    let start = body.find(&opening)? + opening.len();
    let end = body[start..].find(&closing)? + start;
    Some(&body[start..end])
}

fn assert_webvpn_cookie(client: &Client, expected: &str) {
    let cookie = client.cookie().expect("OpenConnect returned no cookie");
    assert!(
        cookie == expected || cookie.ends_with(&format!("; webvpn={expected}")),
        "unexpected OpenConnect cookie: {cookie}"
    );
}

fn auth_response(id: &str, state: &str, form: &str) -> HttpResponse {
    HttpResponse {
        body: format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<config-auth client="vpn" type="auth-request" aggregate-auth-version="2">
  <opaque><state>{state}</state></opaque>
  <auth id="{id}">{form}</auth>
</config-auth>"#
        ),
    }
}

fn success_response(cookie: &str) -> HttpResponse {
    HttpResponse {
        body: format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<config-auth client="vpn" type="complete" aggregate-auth-version="2">
  <session-token>{cookie}</session-token>
  <auth id="success"/>
</config-auth>"#
        ),
    }
}

fn group_login_form() -> &'static str {
    r#"
    <banner>Secondary authentication E2E</banner>
    <message>Choose a group and authenticate</message>
    <form method="post">
      <select name="group_list" label="Group">
        <option value="primary" auth-type="password" selected="true">Primary only</option>
        <option value="dual-fixed" auth-type="password+otp" second-auth="1"
                secondary_username="fixed-backup"
                override-name="fixed-name" override-label="Fixed label">Dual fixed</option>
        <option value="dual-editable" auth-type="password+otp" second-auth="1"
                secondary_username="suggested-backup"
                secondary_username_editable="true">Dual editable</option>
        <option value="noaaa" auth-type="certificate" second-auth="1" noaaa="1">Certificate only</option>
      </select>
      <input type="text" name="username" label="Primary username"/>
      <input type="password" name="password" label="Primary password"/>
      <input type="text" name="secondary_username" label="Secondary username" second-auth="1"/>
      <input type="password" name="secondary_password" label="Secondary password" second-auth="1"/>
      <input type="hidden" name="request_id" value="group-login"/>
    </form>
    "#
}

#[derive(Debug)]
struct FieldSnapshot {
    name: String,
    kind: FormOptionKind,
    value: Option<String>,
    ignored: bool,
    second_auth: bool,
    auth_group: bool,
}

#[derive(Default)]
struct FormTrace {
    callback_index: usize,
    errors: Vec<String>,
}

fn check(trace: &mut FormTrace, condition: bool, message: impl Into<String>) {
    if !condition {
        trace.errors.push(message.into());
    }
}

#[test]
fn preselected_group_is_present_in_initial_xml_post() {
    let _openconnect_guard = serialize_openconnect();
    let server = spawn_server(2, None, |index, body, _| match index {
        0 => {
            require(body, r#"type="init""#)?;
            require(body, "<device-id>OpenHarmony</device-id>")?;
            require(body, "<group-select>primary</group-select>")?;
            require_absent(body, "single-sign-on-v2")?;
            require_absent(body, "single-sign-on-external-browser")?;
            Ok(auth_response(
                "main",
                "preselected-group",
                group_login_form(),
            ))
        }
        1 => {
            require(body, r#"type="auth-reply""#)?;
            require(body, "<device-id>OpenHarmony</device-id>")?;
            require(body, "<group-select>primary</group-select>")?;
            require(body, "<username>primary-user</username>")?;
            require(body, "<password>primary-secret</password>")?;
            Ok(success_response("preselected-group-session"))
        }
        _ => Err(format!("unexpected request {index}")),
    })
    .expect("start TLS server");

    let mut client = Client::builder()
        .url(&server.url)
        .certificate_validator(|_| true)
        .authentication_handler(|form| {
            assert_eq!(
                form.selected_auth_group().map(|choice| choice.name),
                Some("primary".to_owned())
            );
            for mut option in form.options() {
                if option.is_ignored() {
                    continue;
                }
                match option.name().as_deref() {
                    Some("username") => option.set_value("primary-user").unwrap(),
                    Some("password") => option.set_value("primary-secret").unwrap(),
                    _ => {}
                }
            }
            AuthFormResult::Submit
        })
        .build()
        .expect("build client");
    client
        .set_auth_group(Some("primary"))
        .expect("set initial auth group");
    client
        .set_reported_os("OpenHarmony")
        .expect("set OpenHarmony reported OS");
    client.set_external_auth_allowed(false);
    let auth_result = client.obtain_cookie();
    let requests = server.finish();
    auth_result.expect("obtain cookie");
    assert_webvpn_cookie(&client, "preselected-group-session");
    assert_eq!(requests.len(), 2);
}

#[test]
fn server_certificate_pin_uses_openconnect_hash_matching() {
    let _openconnect_guard = serialize_openconnect();
    let CertifiedKey { cert, signing_key } =
        generate_simple_self_signed(["localhost".to_owned()]).expect("generate server certificate");
    let tls = Arc::new(
        ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(
                vec![cert.der().clone()],
                PrivatePkcs8KeyDer::from(signing_key.serialize_der()).into(),
            )
            .expect("build TLS server config"),
    );
    let first_server =
        spawn_server_with_config(2, Arc::clone(&tls), |index, _body, _| match index {
            0 => Ok(auth_response(
                "main",
                "pinned-login",
                r#"<form method="post">
                 <input type="text" name="username" label="Username"/>
                 <input type="password" name="password" label="Password"/>
               </form>"#,
            )),
            1 => Ok(success_response("pinned-session")),
            _ => unreachable!(),
        })
        .expect("start first TLS server");

    let observed_pin = Arc::new(Mutex::new(None::<String>));
    let callback_pin = Arc::clone(&observed_pin);
    let mut first = Client::builder()
        .url(&first_server.url)
        .certificate_validator(move |certificate| {
            *callback_pin.lock().expect("pin lock") = certificate.fingerprint.clone();
            true
        })
        .authentication_handler(fill_primary_credentials)
        .build()
        .expect("build first client");
    first.obtain_cookie().expect("obtain first cookie");
    assert_eq!(first_server.finish().len(), 2);
    let pin = observed_pin
        .lock()
        .expect("pin lock")
        .clone()
        .expect("peer pin");
    drop(first);

    let pinned_server = spawn_server_with_config(2, tls, |index, _body, _| match index {
        0 => Ok(auth_response(
            "main",
            "pinned-login",
            r#"<form method="post">
                     <input type="text" name="username" label="Username"/>
                     <input type="password" name="password" label="Password"/>
                   </form>"#,
        )),
        1 => Ok(success_response("pinned-session")),
        _ => unreachable!(),
    })
    .expect("start pinned TLS server");
    let mut pinned = Client::builder()
        .url(&pinned_server.url)
        .server_certificate_hash(pin)
        .certificate_validator(|_| panic!("pin match must bypass the fallback validator"))
        .authentication_handler(fill_primary_credentials)
        .build()
        .expect("build pinned client");
    pinned.obtain_cookie().expect("obtain pinned cookie");
    assert_webvpn_cookie(&pinned, "pinned-session");
    assert_eq!(pinned_server.finish().len(), 2);
}

fn fill_primary_credentials(form: &mut anyconnect::AuthForm<'_>) -> AuthFormResult {
    for mut option in form.options() {
        match option.name().as_deref() {
            Some("username") => option.set_value("primary-user").unwrap(),
            Some("password") => option.set_value("primary-secret").unwrap(),
            _ => {}
        }
    }
    AuthFormResult::Submit
}

#[test]
#[allow(clippy::too_many_lines)]
fn group_policies_and_all_password_challenges_complete_over_tls() {
    let _openconnect_guard = serialize_openconnect();
    let server = spawn_server(10, None, |index, body, _| {
        match index {
            0 => {
                require(body, r#"type="init""#)?;
                require_absent(body, "<group-select>")?;
                Ok(auth_response("main", "group-primary", group_login_form()))
            }
            1 => {
                require(body, r#"type="init""#)?;
                require(body, "<group-select>dual-fixed</group-select>")?;
                Ok(auth_response("main", "group-fixed", group_login_form()))
            }
            2 => {
                require(body, "<group-select>dual-editable</group-select>")?;
                Ok(auth_response(
                    "main",
                    "group-editable",
                    group_login_form(),
                ))
            }
            3 => {
                require(body, "<group-select>noaaa</group-select>")?;
                Ok(auth_response("main", "group-noaaa", group_login_form()))
            }
            4 => {
                require(body, "<group-select>dual-fixed</group-select>")?;
                Ok(auth_response(
                    "main",
                    "group-submit",
                    group_login_form(),
                ))
            }
            5 => {
                require(body, r#"type="auth-reply""#)?;
                require(body, "<state>group-submit</state>")?;
                require(body, "<group-select>dual-fixed</group-select>")?;
                require(body, "<username>primary-user</username>")?;
                require(body, "<password>primary-secret</password>")?;
                require(
                    body,
                    "<secondary_username>fixed-backup</secondary_username>",
                )?;
                require(
                    body,
                    "<secondary_password>secondary-secret</secondary_password>",
                )?;
                Ok(auth_response(
                    "challenge",
                    "otp",
                    r#"<message>OTP challenge</message><form method="post">
                         <input type="password" name="answer" label="OTP" second-auth="1"/>
                       </form>"#,
                ))
            }
            6 => {
                require(body, "<state>otp</state>")?;
                require(body, "<password>654321</password>")?;
                require_absent(body, "<answer>")?;
                Ok(auth_response(
                    "challenge",
                    "pin",
                    r#"<message>Choose PIN</message><form method="post">
                         <input type="password" name="whichpin" label="New PIN" second-auth="1"/>
                         <input type="password" name="verify_pin" label="Verify PIN" second-auth="1"/>
                       </form>"#,
                ))
            }
            7 => {
                require(body, "<state>pin</state>")?;
                require(body, "<password>1357</password>")?;
                require_absent(body, "verify_pin")?;
                Ok(auth_response(
                    "challenge",
                    "password-change",
                    r#"<message>Change password</message><form method="post">
                         <input type="password" name="new_password" label="New password" second-auth="1"/>
                         <input type="password" name="verify_password" label="Verify password" second-auth="1"/>
                       </form>"#,
                ))
            }
            8 => {
                require(body, "<state>password-change</state>")?;
                require(body, "<password>new-secondary-secret</password>")?;
                require_absent(body, "verify_password")?;
                Ok(auth_response(
                    "challenge",
                    "next-token",
                    r#"<message>Next token</message><form method="post">
                         <input type="password" name="answer" label="Next OTP" second-auth="1"/>
                       </form>"#,
                ))
            }
            9 => {
                require(body, "<state>next-token</state>")?;
                require(body, "<password>777777</password>")?;
                Ok(success_response("e2e-secondary-session"))
            }
            _ => Err(format!("unexpected request {index}")),
        }
    })
    .expect("start TLS server");

    let trace = Arc::new(Mutex::new(FormTrace::default()));
    let callback_trace = Arc::clone(&trace);
    let mut client = Client::builder()
        .url(&server.url)
        .certificate_validator(|_| true)
        .authentication_handler(move |form| {
            let mut trace = callback_trace.lock().expect("form trace lock");
            let callback_index = trace.callback_index;
            trace.callback_index += 1;

            let fields: Vec<_> = form
                .options()
                .map(|option| FieldSnapshot {
                    name: option.name().unwrap_or_default(),
                    kind: option.kind(),
                    value: option.value(),
                    ignored: option.is_ignored(),
                    second_auth: option.is_second_auth(),
                    auth_group: option.is_auth_group(),
                })
                .collect();

            if callback_index <= 4 {
                check(
                    &mut trace,
                    form.id().as_deref() == Some("main"),
                    format!("callback {callback_index}: expected main form"),
                );
                check(
                    &mut trace,
                    form.has_second_auth(),
                    format!("callback {callback_index}: missing second auth"),
                );
                let selected = form.selected_auth_group().map(|choice| choice.name);
                let expected = match callback_index {
                    0 => "primary",
                    1 | 4 => "dual-fixed",
                    2 => "dual-editable",
                    3 => "noaaa",
                    _ => unreachable!(),
                };
                check(
                    &mut trace,
                    selected.as_deref() == Some(expected),
                    format!(
                        "callback {callback_index}: selected group {selected:?}, expected {expected}"
                    ),
                );

                let choices = form.auth_group_choices();
                check(
                    &mut trace,
                    choices.len() == 4,
                    format!("callback {callback_index}: incomplete group choices"),
                );
                if let Some(fixed) = choices.iter().find(|choice| choice.name == "dual-fixed") {
                    check(
                        &mut trace,
                        fixed.second_auth
                            && fixed.secondary_username.as_deref() == Some("fixed-backup")
                            && !fixed.secondary_username_editable
                            && fixed.override_name.as_deref() == Some("fixed-name")
                            && fixed.override_label.as_deref() == Some("Fixed label"),
                        format!("callback {callback_index}: fixed group metadata {fixed:?}"),
                    );
                } else {
                    trace.errors.push("dual-fixed group missing".to_owned());
                }
                if let Some(noaaa) = choices.iter().find(|choice| choice.name == "noaaa") {
                    check(
                        &mut trace,
                        noaaa.no_aaa,
                        "noaaa group flag was not exposed",
                    );
                }

                let group_field = fields.iter().find(|field| field.name == "group_list");
                check(
                    &mut trace,
                    group_field.is_some_and(|field| {
                        field.auth_group && field.kind == FormOptionKind::Select
                    }),
                    "group_list was not identified as the auth-group selector",
                );
                let secondary_user = fields
                    .iter()
                    .find(|field| field.name == "secondary_username");
                let secondary_password = fields
                    .iter()
                    .find(|field| field.name == "secondary_password");
                check(
                    &mut trace,
                    secondary_user.is_some_and(|field| field.second_auth),
                    "secondary username lost its second-auth flag",
                );
                match callback_index {
                    0 => {
                        check(
                            &mut trace,
                            !form.has_active_second_auth()
                                && secondary_user.is_some_and(|field| field.ignored)
                                && secondary_password.is_some_and(|field| field.ignored),
                            "primary-only group did not suppress second auth",
                        );
                    }
                    1 | 4 => {
                        check(
                            &mut trace,
                            form.has_active_second_auth()
                                && secondary_user.is_some_and(|field| {
                                    field.ignored
                                        && field.value.as_deref() == Some("fixed-backup")
                                })
                                && secondary_password.is_some_and(|field| !field.ignored),
                            "fixed secondary username policy was not applied",
                        );
                    }
                    2 => {
                        check(
                            &mut trace,
                            form.has_active_second_auth()
                                && secondary_user.is_some_and(|field| {
                                    !field.ignored
                                        && field.value.as_deref() == Some("suggested-backup")
                                }),
                            "editable secondary username policy was not applied",
                        );
                    }
                    3 => {
                        let all_credentials_ignored = fields
                            .iter()
                            .filter(|field| {
                                matches!(
                                    field.kind,
                                    FormOptionKind::Text | FormOptionKind::Password
                                )
                            })
                            .all(|field| field.ignored);
                        check(
                            &mut trace,
                            all_credentials_ignored && !form.has_active_second_auth(),
                            "noaaa group did not suppress all AAA credential fields",
                        );
                    }
                    _ => unreachable!(),
                }

                if callback_index < 4 {
                    let next_group = match callback_index {
                        0 | 3 => "dual-fixed",
                        1 => "dual-editable",
                        2 => "noaaa",
                        _ => unreachable!(),
                    };
                    if let Err(error) = form.set_auth_group(next_group) {
                        trace.errors.push(error.to_string());
                        return AuthFormResult::Error;
                    }
                    return AuthFormResult::NewGroup;
                }

                if let Err(error) = form.set_auth_group("dual-fixed") {
                    trace.errors.push(error.to_string());
                    return AuthFormResult::Error;
                }
                for mut option in form.options() {
                    let value = match option.name().as_deref() {
                        Some("username") => Some("primary-user"),
                        Some("password") => Some("primary-secret"),
                        Some("secondary_password") => Some("secondary-secret"),
                        _ => None,
                    };
                    if let Some(value) = value {
                        if let Err(error) = option.set_value(value) {
                            trace.errors.push(error.to_string());
                            return AuthFormResult::Error;
                        }
                    }
                }
                return AuthFormResult::Submit;
            }

            check(
                &mut trace,
                form.is_challenge() && form.has_active_second_auth(),
                format!("callback {callback_index}: expected active second-auth challenge"),
            );
            let values: &[(&str, &str)] = match callback_index {
                5 => &[("answer", "654321")],
                6 => &[("whichpin", "1357"), ("verify_pin", "1357")],
                7 => &[
                    ("new_password", "new-secondary-secret"),
                    ("verify_password", "new-secondary-secret"),
                ],
                8 => &[("answer", "777777")],
                _ => {
                    trace
                        .errors
                        .push(format!("unexpected callback {callback_index}"));
                    return AuthFormResult::Error;
                }
            };
            for mut option in form.options() {
                if let Some((_, value)) = values
                    .iter()
                    .find(|(name, _)| option.name().as_deref() == Some(*name))
                {
                    if let Err(error) = option.set_value(value) {
                        trace.errors.push(error.to_string());
                        return AuthFormResult::Error;
                    }
                }
            }
            AuthFormResult::Submit
        })
        .build()
        .expect("build client");

    let authentication = client.obtain_cookie();
    let requests = server.finish();
    authentication.expect("complete secondary auth");
    assert_webvpn_cookie(&client, "e2e-secondary-session");
    assert_eq!(requests.len(), 10);
    let trace = trace.lock().expect("form trace lock");
    assert_eq!(trace.callback_index, 9);
    assert!(trace.errors.is_empty(), "{:?}", trace.errors);
}

#[derive(Default)]
struct TokenTrace {
    callback_saw_token: bool,
    lock_calls: usize,
    persisted_token: Option<String>,
    errors: Vec<String>,
}

#[test]
fn hotp_second_factor_refreshes_and_persists_its_counter_over_tls() {
    let _openconnect_guard = serialize_openconnect();
    let server = spawn_server(2, None, |index, body, _| match index {
        0 => {
            require(body, r#"type="init""#)?;
            Ok(auth_response(
                "main",
                "hotp-login",
                r#"<message>HOTP login</message><form method="post">
                     <input type="text" name="username" label="Username"/>
                     <input type="password" name="password" label="Password"/>
                     <input type="password" name="secondary_password" label="HOTP" second-auth="1"/>
                   </form>"#,
            ))
        }
        1 => {
            require(body, "<state>hotp-login</state>")?;
            require(body, "<username>hotp-user</username>")?;
            require(body, "<password>primary-password</password>")?;
            require(body, "<secondary_password>287082</secondary_password>")?;
            Ok(success_response("e2e-hotp-session"))
        }
        _ => Err(format!("unexpected request {index}")),
    })
    .expect("start TLS server");

    let trace = Arc::new(Mutex::new(TokenTrace::default()));
    let form_trace = Arc::clone(&trace);
    let lock_trace = Arc::clone(&trace);
    let unlock_trace = Arc::clone(&trace);
    let mut client = Client::builder()
        .url(&server.url)
        .certificate_validator(|_| true)
        .authentication_handler(move |form| {
            let mut trace = form_trace.lock().expect("token trace lock");
            for mut option in form.options() {
                match option.name().as_deref() {
                    Some("username") => {
                        if let Err(error) = option.set_value("hotp-user") {
                            trace.errors.push(error.to_string());
                            return AuthFormResult::Error;
                        }
                    }
                    Some("password") => {
                        if let Err(error) = option.set_value("primary-password") {
                            trace.errors.push(error.to_string());
                            return AuthFormResult::Error;
                        }
                    }
                    Some("secondary_password") => {
                        trace.callback_saw_token = option.kind() == FormOptionKind::Token
                            && option.is_second_auth()
                            && !option.is_ignored();
                    }
                    _ => {}
                }
            }
            AuthFormResult::Submit
        })
        .token_storage_handlers(
            move || {
                let mut trace = lock_trace.lock().expect("token trace lock");
                trace.lock_calls += 1;
                TokenLockResult::Updated(format!("base32:{RFC_4226_SECRET},1"))
            },
            move |new_token| {
                unlock_trace
                    .lock()
                    .expect("token trace lock")
                    .persisted_token = new_token.map(str::to_owned);
                true
            },
        )
        .build()
        .expect("build client");
    client
        .set_token_mode(
            TokenMode::Hotp,
            Some(&format!("base32:{RFC_4226_SECRET},0")),
        )
        .expect("configure HOTP");

    client.obtain_cookie().expect("complete HOTP auth");
    assert_webvpn_cookie(&client, "e2e-hotp-session");
    assert_eq!(server.finish().len(), 2);
    let trace = trace.lock().expect("token trace lock");
    assert!(trace.callback_saw_token);
    assert_eq!(trace.lock_calls, 1);
    assert_eq!(
        trace.persisted_token.as_deref(),
        Some("base32:GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ,2")
    );
    assert!(trace.errors.is_empty(), "{:?}", trace.errors);
}

#[test]
fn totp_second_factor_is_generated_over_tls() {
    let _openconnect_guard = serialize_openconnect();
    let server = spawn_server(2, None, |index, body, _| match index {
        0 => Ok(auth_response(
            "main",
            "totp-login",
            r#"<message>TOTP login</message><form method="post">
                 <input type="text" name="username" label="Username"/>
                 <input type="password" name="secondary_password" label="TOTP" second-auth="1"/>
               </form>"#,
        )),
        1 => {
            require(body, "<username>totp-user</username>")?;
            let token = element_text(body, "secondary_password")
                .ok_or_else(|| format!("TOTP was not submitted:\n{body}"))?;
            if token.len() != 6 || !token.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(format!("invalid generated TOTP {token:?}"));
            }
            Ok(success_response("e2e-totp-session"))
        }
        _ => Err(format!("unexpected request {index}")),
    })
    .expect("start TLS server");

    let saw_token = Arc::new(Mutex::new(false));
    let callback_saw_token = Arc::clone(&saw_token);
    let saw_dns_override = Arc::new(Mutex::new(false));
    let callback_saw_dns_override = Arc::clone(&saw_dns_override);
    let copied_peer_certificate = Arc::new(Mutex::new(false));
    let callback_copied_peer_certificate = Arc::clone(&copied_peer_certificate);
    let mobile_url = server
        .url
        .replacen("127.0.0.1", "vpn.mobile.example.test", 1);
    let mut client = Client::builder()
        .url(mobile_url)
        .dns_resolver(move |hostname| {
            if hostname == "vpn.mobile.example.test" {
                *callback_saw_dns_override.lock().expect("DNS trace lock") = true;
                DnsResolution::Addresses(vec![IpAddr::V4(Ipv4Addr::LOCALHOST)])
            } else {
                DnsResolution::System
            }
        })
        .certificate_validator(move |certificate| {
            *callback_copied_peer_certificate
                .lock()
                .expect("certificate trace lock") = certificate
                .details
                .as_ref()
                .is_some_and(|details| !details.is_empty())
                && certificate.der.as_ref().is_some_and(|der| !der.is_empty())
                && !certificate.chain_der.is_empty();
            true
        })
        .authentication_handler(move |form| {
            for mut option in form.options() {
                match option.name().as_deref() {
                    Some("username") if option.set_value("totp-user").is_err() => {
                        return AuthFormResult::Error;
                    }
                    Some("secondary_password") => {
                        *callback_saw_token.lock().expect("TOTP trace lock") = option.kind()
                            == FormOptionKind::Token
                            && option.is_second_auth()
                            && !option.is_ignored();
                    }
                    _ => {}
                }
            }
            AuthFormResult::Submit
        })
        .build()
        .expect("build client");
    client
        .set_token_mode(TokenMode::Totp, Some(&format!("base32:{RFC_4226_SECRET}")))
        .expect("configure TOTP");

    client.obtain_cookie().expect("complete TOTP auth");
    assert_webvpn_cookie(&client, "e2e-totp-session");
    assert_eq!(server.finish().len(), 2);
    assert!(*saw_token.lock().expect("TOTP trace lock"));
    assert!(*saw_dns_override.lock().expect("DNS trace lock"));
    assert!(
        *copied_peer_certificate
            .lock()
            .expect("certificate trace lock")
    );
}

#[test]
fn secondary_client_certificate_completes_multiple_certificate_auth() {
    let _openconnect_guard = serialize_openconnect();
    let certificates = TestCertificateFiles::create().expect("materialize client certificates");
    let server = spawn_server(
        2,
        Some(certificates.ca_der.clone()),
        |index, body, has_peer_certificate| match index {
            0 => {
                require(body, r#"type="init""#)?;
                if !has_peer_certificate {
                    return Err("primary TLS client certificate was not sent".to_owned());
                }
                Ok(HttpResponse {
                    body: r#"<?xml version="1.0" encoding="UTF-8"?>
<config-auth client="vpn" type="auth-request" aggregate-auth-version="2">
  <multiple-client-cert-request><hash-algorithm>sha256</hash-algorithm></multiple-client-cert-request>
  <cert-authenticated/>
</config-auth>"#
                        .to_owned(),
                })
            }
            1 => {
                if !has_peer_certificate {
                    return Err("primary TLS client certificate was lost".to_owned());
                }
                require(body, r#"type="auth-reply""#)?;
                require(body, r#"client-cert-chain cert-store="1M""#)?;
                require(body, r"client-cert-sent-via-protocol")?;
                require(body, r#"client-cert-chain cert-store="1U""#)?;
                require(body, r#"client-cert cert-format="pkcs7""#)?;
                require(
                    body,
                    r#"client-cert-auth-signature hash-algorithm-chosen="sha256""#,
                )?;
                Ok(success_response("e2e-multicert-session"))
            }
            _ => Err(format!("unexpected request {index}")),
        },
    )
    .expect("start TLS server");

    let mut client = Client::builder()
        .url(&server.url)
        .certificate_validator(|_| true)
        .build()
        .expect("build client");
    client
        .set_client_certificate(
            certificates.path("primary-cert.pem").to_string_lossy(),
            certificates.path("primary-key.pem").to_string_lossy(),
        )
        .expect("configure primary client certificate");
    client
        .set_secondary_client_certificate(
            certificates.path("secondary-cert.pem").to_string_lossy(),
            certificates.path("secondary-key.pem").to_string_lossy(),
        )
        .expect("configure secondary client certificate");

    client
        .obtain_cookie()
        .expect("complete multiple-certificate authentication");
    assert_webvpn_cookie(&client, "e2e-multicert-session");
    assert_eq!(server.finish().len(), 2);
}
