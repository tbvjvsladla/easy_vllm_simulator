//! Owned loopback peers verify direct TLS, CONNECT, scope and typed errors.

use agent_runtime_support::json::wire::Text;
use recipe_runtime::tls_trust;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::{ServerConfig, ServerConnection};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream};
use std::os::fd::{FromRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use upstream_runtime::fetch_https::jsonl::{answer_with, OPERATION};
use upstream_runtime::fetch_https::{
    fetch_https_text_of, fetch_https_text_with, FetchEnvironment, SCOPE,
};
use upstream_runtime::http_direct::{
    Dial, ErrorValue, FetchFailure, Link, ProxyEnvironment, TransportFailure, UreqDialer, Wire,
};
use upstream_runtime::tagged::{read as loads, Argument, ArgumentMap};

const IO_TIMEOUT: Duration = Duration::from_secs(5);
const DEFAULT_CONNECT_REPLY: &[u8] = b"HTTP/1.1 200 Connection Established\r\n\r\n";

fn member<'a>(value: &'a Argument, key: &str) -> &'a Argument {
    match value {
        Argument::Dict(map) => map
            .get(key)
            .unwrap_or_else(|| panic!("no member {key} in {}", value.repr())),
        other => panic!("not an object: {}", other.repr()),
    }
}

fn text_of(value: &Argument) -> String {
    match value {
        Argument::Str(text) => text.as_str().map(str::to_owned).expect("text"),
        other => panic!("not text: {}", other.repr()),
    }
}

fn list(value: &Argument) -> &[Argument] {
    match value {
        Argument::List(items) => items,
        other => panic!("not an array: {}", other.repr()),
    }
}

struct TestData {
    trusted_ca: PathBuf,
    wrong_ca: PathBuf,
    empty_ca_dir: PathBuf,
}

fn test_data() -> TestData {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("checks/data/transport_pki");
    TestData {
        trusted_ca: directory.join("ca.pem"),
        wrong_ca: directory.join("unrelated.pem"),
        empty_ca_dir: directory,
    }
}

impl TestData {
    fn server_config(&self) -> Arc<ServerConfig> {
        let chain =
            vec![
                CertificateDer::from_pem_slice(include_bytes!("data/transport_pki/leaf.pem"))
                    .expect("test peer certificate"),
            ];
        let key = PrivateKeyDer::try_from(include_bytes!("data/transport_pki/leaf.pk8").to_vec())
            .expect("test peer key");
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        Arc::new(
            ServerConfig::builder_with_provider(provider)
                .with_protocol_versions(rustls::ALL_VERSIONS)
                .expect("TLS versions")
                .with_no_client_auth()
                .with_single_cert(chain, key)
                .expect("the owned leaf and key belong together"),
        )
    }

    /// The trust of a saved case: the CA file of `client_trust` and the empty CA directory, nothing from the host.
    fn trust(&self, client_trust: &str) -> tls_trust::Environment {
        let file = match client_trust {
            "trusted" => &self.trusted_ca,
            "wrong-root" => &self.wrong_ca,
            other => panic!("unknown saved trust {other}"),
        };
        tls_trust::Environment {
            ssl_cert_file: Some(file.clone().into_os_string()),
            ssl_cert_dir: Some(self.empty_ca_dir.clone().into_os_string()),
            default_file: None,
            default_directories: Vec::new(),
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------------------
// The owned loopback peer: a TLS server (direct), or an HTTP proxy that tunnels to the same TLS server (CONNECT). It records the plaintext
// wire it can observe, in the saved peer's event vocabulary.
// ---------------------------------------------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
enum Event {
    TcpAccept,
    ConnectRequest(Vec<u8>),
    ConnectResponse(Vec<u8>),
    TlsSni(Option<String>),
    TlsReady,
    /// The server's own error text is auxiliary (it describes the client's alert), so only the event is compared.
    TlsError,
    HttpRequest(Vec<u8>),
    HttpResponse(Vec<u8>),
}

#[derive(Clone)]
enum Behavior {
    /// Speak TLS with this configuration and answer the one request with `response`.
    Tls {
        config: Arc<ServerConfig>,
        response: Vec<u8>,
    },
    /// Do not speak TLS: read what the client sends first, answer with these bytes, close.
    NotTls(Vec<u8>),
}

#[derive(Clone)]
struct Plan {
    /// Behave as an HTTP proxy first: read a `CONNECT` head, answer `connect_reply`.
    proxy: bool,
    connect_reply: Option<Vec<u8>>,
    stop_after_connect: bool,
    behavior: Behavior,
}

struct Peer {
    address: String,
    events: Arc<Mutex<Vec<Event>>>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

fn read_head(stream: &mut dyn Read) -> Option<Vec<u8>> {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        match stream.read(&mut byte) {
            Ok(1) => head.push(byte[0]),
            _ => return None,
        }
        assert!(head.len() <= 65536, "peer request head bound exceeded");
    }
    Some(head)
}

fn serve(mut stream: TcpStream, plan: &Plan, events: &Mutex<Vec<Event>>) {
    let push = |event: Event| events.lock().unwrap().push(event);
    stream.set_read_timeout(Some(IO_TIMEOUT)).ok();
    stream.set_write_timeout(Some(IO_TIMEOUT)).ok();
    push(Event::TcpAccept);
    if plan.proxy {
        let Some(head) = read_head(&mut stream) else {
            return;
        };
        push(Event::ConnectRequest(head));
        let reply = plan
            .connect_reply
            .clone()
            .unwrap_or_else(|| DEFAULT_CONNECT_REPLY.to_vec());
        let _ = stream.write_all(&reply);
        push(Event::ConnectResponse(reply));
        if plan.stop_after_connect {
            return;
        }
    }
    match &plan.behavior {
        Behavior::NotTls(bytes) => {
            let mut first = [0u8; 1024];
            let _ = stream.read(&mut first);
            let _ = stream.write_all(bytes);
        }
        Behavior::Tls { config, response } => {
            let mut connection = ServerConnection::new(config.clone()).expect("server session");
            let handshake: std::io::Result<()> = (|| {
                while connection.is_handshaking() {
                    connection.complete_io(&mut stream)?;
                }
                Ok(())
            })();
            push(Event::TlsSni(connection.server_name().map(str::to_string)));
            if handshake.is_err() {
                push(Event::TlsError);
                return;
            }
            push(Event::TlsReady);
            let mut tls = rustls::Stream::new(&mut connection, &mut stream);
            let Some(head) = read_head(&mut tls) else {
                return;
            };
            push(Event::HttpRequest(head));
            let _ = tls.write_all(response).and_then(|()| tls.flush());
            push(Event::HttpResponse(response.clone()));
            connection.send_close_notify();
            let _ = connection.complete_io(&mut stream);
        }
    }
}

impl Peer {
    fn start(plan: Plan) -> Peer {
        let listener = TcpListener::bind("127.0.0.1:0").expect("owned loopback listener");
        let address = listener.local_addr().expect("address").to_string();
        let events = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (events, stop) = (events.clone(), stop.clone());
            std::thread::spawn(move || {
                for incoming in listener.incoming() {
                    if stop.load(Ordering::SeqCst) {
                        return;
                    }
                    if let Ok(stream) = incoming {
                        serve(stream, &plan, &events);
                    }
                }
            })
        };
        Peer {
            address,
            events,
            stop,
            thread: Some(thread),
        }
    }

    fn finish(mut self) -> Vec<Event> {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(&self.address);
        if let Some(thread) = self.thread.take() {
            thread.join().expect("peer thread");
        }
        let events = self.events.lock().unwrap().clone();
        events
    }
}

fn tls_plan(data: &TestData, response: &[u8]) -> Plan {
    Plan {
        proxy: false,
        connect_reply: None,
        stop_after_connect: false,
        behavior: Behavior::Tls {
            config: data.server_config(),
            response: response.to_vec(),
        },
    }
}

// ---------------------------------------------------------------------------------------------------------------------------
// Driving the production JSON service, in process or as the normal program.
// ---------------------------------------------------------------------------------------------------------------------------

fn request_line(id: &str, operation: &str, url: &str) -> String {
    let args = vec![Argument::List(vec![
        Argument::str("str"),
        Argument::str(url),
    ])];
    let mut row = ArgumentMap::new();
    row.set("id", Argument::str(id));
    row.set("operation", Argument::str(operation));
    row.set(
        "args_dto",
        Argument::List(vec![Argument::str("list"), Argument::List(args)]),
    );
    Argument::Dict(row).dumps_ascii().expect("request")
}

fn kind_of(record: &Argument) -> String {
    text_of(member(record, "kind"))
}

/// What one run of a saved case is given: its URL, the proxy variable (the owned proxy) and the CA sources.
fn path_bytes(path: &Path) -> Vec<u8> {
    std::os::unix::ffi::OsStrExt::as_bytes(path.as_os_str()).to_vec()
}

struct ProgramRun {
    records: Vec<Argument>,
    status: std::process::ExitStatus,
    stderr: Vec<u8>,
}

/// The normal program as a subprocess with exactly `environment`; its pid, first exit status, raw streams and environment are kept under
/// `R35_TLS_LOG_DIR` when that (test-only) variable names a directory, as `<tag>.{pid,exit,stdout.bin,stderr.bin,environment}`.
fn run_program(tag: &str, lines: &[String], environment: &[(Vec<u8>, Vec<u8>)]) -> ProgramRun {
    use std::os::unix::ffi::OsStringExt;
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_upstream_https_api"));
    command
        .arg("evaluate-jsonl")
        .env_clear()
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    for (name, value) in environment {
        command.env(
            std::ffi::OsString::from_vec(name.clone()),
            std::ffi::OsString::from_vec(value.clone()),
        );
    }
    let mut child = command.spawn().expect("the normal program starts");
    let pid = child.id();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(lines.join("\n").as_bytes())
        .unwrap();
    let output = child.wait_with_output().expect("program output");
    if let Ok(directory) = std::env::var("R35_TLS_LOG_DIR") {
        let base = Path::new(&directory);
        std::fs::write(base.join(format!("{tag}.pid")), format!("{pid}\n")).unwrap();
        std::fs::write(
            base.join(format!("{tag}.exit")),
            format!("{:?}\n", output.status.code()),
        )
        .unwrap();
        std::fs::write(base.join(format!("{tag}.stdout.bin")), &output.stdout).unwrap();
        std::fs::write(base.join(format!("{tag}.stderr.bin")), &output.stderr).unwrap();
        let shown: Vec<String> = environment
            .iter()
            .map(|(name, value)| {
                let hex = |bytes: &[u8]| -> String {
                    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
                };
                format!("key_hex={} value_hex={}", hex(name), hex(value))
            })
            .collect();
        std::fs::write(base.join(format!("{tag}.environment")), shown.join("\n")).unwrap();
    }
    let records = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| loads(line).unwrap())
        .collect();
    ProgramRun {
        records,
        status: output.status,
        stderr: output.stderr,
    }
}

fn environment_for(data: &TestData, proxy: Option<&str>) -> FetchEnvironment {
    FetchEnvironment {
        proxies: ProxyEnvironment::from_pairs(
            proxy
                .iter()
                .map(|value| ("https_proxy".to_string(), value.to_string())),
        ),
        trust: data.trust("trusted"),
    }
}

fn fetch(url: &str, environment: &FetchEnvironment) -> Result<String, FetchFailure> {
    fetch_https_text_with(url, environment, &UreqDialer::new())
}

fn refusal_boundary(outcome: Result<String, FetchFailure>) -> String {
    match outcome {
        Err(FetchFailure::OutOfScope(refusal)) => refusal.boundary.to_string(),
        other => panic!("expected a named refusal, got {other:?}"),
    }
}

#[test]
fn the_typed_api_returns_text_and_the_exception_chain() {
    let data = test_data();
    let ok = Peer::start(tls_plan(
        &data,
        b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\nConnection: close\r\n\r\nTLS \xed\x95\x9c\xea\xb8\x80",
    ));
    let environment = environment_for(&data, None);
    assert_eq!(
        fetch(&format!("https://{}/x", ok.address), &environment).unwrap(),
        "TLS 한글"
    );
    let events = ok.finish();
    let Event::HttpRequest(request) = &events[3] else {
        panic!("the fourth event is the request: {events:?}")
    };
    assert!(
        request.starts_with(b"GET /x HTTP/1.1\r\nAccept-Encoding: identity\r\nHost: 127.0.0.1:")
    );

    let wrong = Peer::start(tls_plan(&data, b"unused"));
    let mut untrusted = environment_for(&data, None);
    untrusted.trust = data.trust("wrong-root");
    let Err(FetchFailure::Raised(error)) =
        fetch(&format!("https://{}/x", wrong.address), &untrusted)
    else {
        panic!("a certificate the trust does not cover raises")
    };
    assert_eq!((error.class(), error.module), ("URLError", "urllib.error"));
    assert!(error
        .message
        .starts_with("<urlopen error [SSL: CERTIFICATE_VERIFY_FAILED]"));
    let Some(Link::Context(certificate)) = &error.link else {
        panic!("the certificate error is the URL error's context");
    };
    assert_eq!(
        (certificate.class(), certificate.module),
        ("SSLCertVerificationError", "ssl")
    );
    assert!(matches!(
        error.attributes.iter().find(|(name, _)| *name == "reason"),
        Some((_, ErrorValue::Exception(reason))) if reason.message == certificate.message
    ));
    assert_eq!(wrong.finish().last(), Some(&Event::TlsError));
}

#[test]
fn other_schemes_and_proxy_settings_are_refused_by_name_before_any_connection() {
    let data = test_data();
    let dialer = RecordingDialer::default();
    let fetch = |url: &str, environment: &FetchEnvironment| {
        fetch_https_text_with(url, environment, &dialer)
    };
    let url = "https://target.example:443/x";
    let proxied = |value: &str| environment_for(&data, Some(value));
    assert_eq!(
        refusal_boundary(fetch("http://127.0.0.1:9/x", &environment_for(&data, None))),
        "scheme"
    );
    assert_eq!(
        refusal_boundary(fetch("ftp://127.0.0.1:9/x", &environment_for(&data, None))),
        "scheme"
    );
    assert_eq!(
        refusal_boundary(fetch(url, &proxied("http://user:pw@127.0.0.1:9"))),
        "proxy_credentials"
    );
    assert_eq!(
        refusal_boundary(fetch(url, &proxied("socks5://127.0.0.1:9"))),
        "proxy_scheme"
    );
    assert_eq!(
        refusal_boundary(fetch(url, &proxied("http://127.0.0.1"))),
        "proxy_hostport"
    );
    let mut bypass = proxied("http://127.0.0.1:9");
    bypass.proxies = ProxyEnvironment::from_pairs([
        ("https_proxy".to_string(), "http://127.0.0.1:9".to_string()),
        ("no_proxy".to_string(), "127.0.0.1".to_string()),
    ]);
    assert_eq!(
        refusal_boundary(fetch(url, &bypass)),
        "no_proxy_environment"
    );
    assert!(dialer.0.into_inner().unwrap().is_empty());
}

#[test]
fn a_configured_proxy_is_never_bypassed() {
    let data = test_data();
    let dialer = RecordingDialer::default();
    let environment = environment_for(&data, Some("http://proxy.example:9050"));
    let outcome = fetch_https_text_with("https://target.example:443/x", &environment, &dialer);
    assert!(
        matches!(&outcome, Err(FetchFailure::Transport(failure)) if failure.phase == "connect"),
        "{outcome:?}"
    );
    assert_eq!(
        dialer.0.into_inner().unwrap(),
        [("proxy.example".to_owned(), 9050)]
    );
}

#[test]
fn failures_without_a_captured_python_spelling_are_transport_failures() {
    let data = test_data();
    let environment = environment_for(&data, None);
    let phase_of = |plan: Plan| {
        let peer = Peer::start(plan);
        let outcome = fetch(&format!("https://{}/x", peer.address), &environment);
        peer.finish();
        match outcome {
            Err(FetchFailure::Transport(failure)) => failure.phase,
            other => panic!("expected a transport failure, got {other:?}"),
        }
    };
    let not_tls = |bytes: &[u8]| Plan {
        proxy: false,
        connect_reply: None,
        stop_after_connect: false,
        behavior: Behavior::NotTls(bytes.to_vec()),
    };
    // a peer that answers a ClientHello with text, and one that closes at once
    assert_eq!(
        phase_of(not_tls(b"HTTP/1.1 400 Bad Request\r\n\r\n")),
        "tls_handshake"
    );
    assert_eq!(phase_of(not_tls(b"")), "tls_handshake");
    let mut bound = libc::sockaddr_in {
        sin_family: libc::AF_INET as libc::sa_family_t,
        sin_port: 0,
        sin_addr: libc::in_addr {
            s_addr: libc::INADDR_LOOPBACK.to_be(),
        },
        sin_zero: [0; 8],
    };
    let mut len = std::mem::size_of_val(&bound) as libc::socklen_t;
    // SAFETY: An owned TCP fd and sized IPv4 buffer reserve the port without listening.
    let reservation = unsafe {
        let fd = libc::socket(libc::AF_INET, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0);
        assert!(fd >= 0, "socket: {}", std::io::Error::last_os_error());
        let socket = OwnedFd::from_raw_fd(fd);
        assert_eq!(
            libc::bind(fd, std::ptr::from_ref(&bound).cast(), len),
            0,
            "bind: {}",
            std::io::Error::last_os_error()
        );
        assert_eq!(
            libc::getsockname(fd, std::ptr::from_mut(&mut bound).cast(), &mut len),
            0,
            "getsockname: {}",
            std::io::Error::last_os_error()
        );
        socket
    };
    let address = SocketAddrV4::new(Ipv4Addr::LOCALHOST, u16::from_be(bound.sin_port));
    let outcome = fetch(&format!("https://{address}/x"), &environment);
    drop(reservation);
    assert!(
        matches!(&outcome, Err(FetchFailure::Transport(f)) if f.phase == "connect"),
        "{outcome:?}"
    );
}

#[test]
fn a_redirect_over_tls_is_followed_over_a_new_connection_not_refused() {
    let data = test_data();
    let peer = Peer::start(tls_plan(
        &data,
        b"HTTP/1.1 302 Found\r\nLocation: /elsewhere\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
    ));
    let outcome = fetch(
        &format!("https://{}/x", peer.address),
        &environment_for(&data, None),
    );
    // the shared opener follows the 302 over new tunnel/TLS connections; this peer answers every hop with the same redirect, so the chain ends
    // where `HTTPRedirectHandler` ends it: `max_repeats` (4) repeats of the target after the first request, five connections, then the
    // "infinite loop" `HTTPError`, never the old refusal by name
    let Err(FetchFailure::Raised(error)) = outcome else {
        panic!("a redirect loop is an HTTPError: {outcome:?}")
    };
    assert_eq!(error.class(), "HTTPError");
    assert!(error.message.contains("would lead to an infinite loop"));
    let events = peer.finish();
    assert_eq!(events.iter().filter(|e| **e == Event::TcpAccept).count(), 5);
    // a 30x without a Location is the plain HTTPError of the shared handler
    let bare = Peer::start(tls_plan(
        &data,
        b"HTTP/1.1 301 Moved\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
    ));
    let outcome = fetch(
        &format!("https://{}/x", bare.address),
        &environment_for(&data, None),
    );
    let Err(FetchFailure::Raised(error)) = outcome else {
        panic!("a redirect without Location is an HTTPError")
    };
    assert_eq!(error.class(), "HTTPError");
    bare.finish();
}

#[test]
fn the_tunnel_carries_the_logical_host_and_never_the_proxy_address() {
    let data = test_data();
    let proxy = Peer::start(Plan {
        proxy: true,
        ..tls_plan(
            &data,
            b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
        )
    });
    let environment = environment_for(&data, Some(&format!("http://{}", proxy.address)));
    assert_eq!(
        fetch("https://api.github.com:443/x?q=1", &environment).unwrap(),
        "ok"
    );
    let events = proxy.finish();
    assert_eq!(
        events[1],
        Event::ConnectRequest(
            b"CONNECT api.github.com:443 HTTP/1.1\r\nHost: api.github.com:443\r\n\r\n".to_vec()
        )
    );
    assert_eq!(events[3], Event::TlsSni(Some("api.github.com".to_string())));
    // `Host` of the GET is the URL's host as written (with its port here), the target keeps the query
    assert_eq!(
        events[5],
        Event::HttpRequest(
            b"GET /x?q=1 HTTP/1.1\r\nAccept-Encoding: identity\r\nHost: api.github.com:443\r\nUser-Agent: Python-urllib/3.12\r\nConnection: close\r\n\r\n"
                .to_vec()
        )
    );
}

#[test]
fn the_normal_program_ignores_unrelated_non_unicode_environment_but_not_a_proxy() {
    let data = test_data();
    let peer = Peer::start(tls_plan(
        &data,
        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nab",
    ));
    let trust = vec![
        (b"SSL_CERT_FILE".to_vec(), path_bytes(&data.trusted_ca)),
        (b"SSL_CERT_DIR".to_vec(), path_bytes(&data.empty_ca_dir)),
    ];
    let mut environment = trust.clone();
    environment.push((b"VAL_AGENT_PUBLIC_HTTP_FIXTURE".to_vec(), vec![0xff]));
    environment.push((b"UNRELATED\xffNAME".to_vec(), vec![0xfe, 0xff]));
    let line = request_line(
        "env-nonunicode",
        OPERATION,
        &format!("https://{}/x", peer.address),
    );
    let run = run_program("env-nonunicode", &[line], &environment);
    assert!(
        run.status.success(),
        "{:?}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert!(run.stderr.is_empty());
    assert_eq!(kind_of(&run.records[0]), "value");
    assert_eq!(member(&run.records[0], "value").repr(), "['str', 'ab']");
    assert_eq!(
        peer.finish()
            .iter()
            .filter(|e| **e == Event::TlsReady)
            .count(),
        1
    );

    // a known proxy variable whose bytes are not UTF-8 is neither ignored nor used: the program refuses it by name and connects nowhere
    let target = Peer::start(tls_plan(&data, b"unused"));
    let mut environment = trust;
    environment.push((b"https_proxy".to_vec(), vec![0xff, b':', b'1']));
    environment.push((b"UNRELATED\xffNAME".to_vec(), vec![0xff]));
    let line = request_line(
        "env-proxy",
        OPERATION,
        &format!("https://{}/x", target.address),
    );
    let run = run_program("env-proxy", &[line], &environment);
    assert!(run.status.success());
    assert!(run.stderr.is_empty());
    assert_eq!(kind_of(&run.records[0]), "out_of_scope");
    assert_eq!(
        text_of(member(&run.records[0], "boundary")),
        "proxy_environment"
    );
    assert!(target.finish().is_empty());
}

#[test]
fn the_normal_program_answers_json_lines_and_refuses_other_operations() {
    let lines = [
        request_line("program-scheme", OPERATION, "http://127.0.0.1:9/x"),
        request_line(
            "program-op",
            "resolve_torch_pin.fetch_http_direct",
            "https://127.0.0.1:9/x",
        ),
        request_line("program-arg", OPERATION, "https://127.0.0.1:9/x")
            .replace("\"args_dto\"", "\"kwargs_dto\""),
    ];
    let run = run_program("program-empty-environment", &lines, &[]);
    assert!(
        run.status.success(),
        "{:?}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert!(run.stderr.is_empty());
    assert_eq!(run.records.len(), 3);
    assert_eq!(kind_of(&run.records[0]), "out_of_scope");
    assert_eq!(text_of(member(&run.records[1], "type")), "RequestError");
    assert_eq!(text_of(member(&run.records[0], "scope")), SCOPE);
}

// ---------------------------------------------------------------------------------------------------------------------------
// The production sources hold no baseline data, no external process and no way around the verification.
// ---------------------------------------------------------------------------------------------------------------------------

#[test]
fn production_sources_hold_no_saved_data_or_verification_bypass() {
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files: Vec<PathBuf> = std::fs::read_dir(source.join("fetch_https"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    files.push(source.join("bin/upstream_https_api.rs"));
    files.push(source.join("jsonl_program.rs"));
    assert!(files.len() >= 8);
    for file in files {
        let text = std::fs::read_to_string(&file).unwrap();
        // the unit-test modules inside a file are the test plane; only the production part is scanned
        let production = text.split("#[cfg(test)]").next().unwrap();
        for forbidden in [
            "fetch-tls-0",
            "cases.json",
            "R35_FETCH",
            "R35_TLS",
            "std::process::Command",
            "python3",
            "\"openssl\"",
            "\"curl\"",
            "std::net::TcpListener",
            "get_json_bytes",
            "dangerous()",
            "danger::",
            "with_custom_certificate_verifier",
            "SSLKEYLOGFILE",
            "verify_hostname",
        ] {
            assert!(
                !production.contains(forbidden),
                "{} holds {forbidden}",
                file.display()
            );
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------------------
// The request line is checked before any connection: the typed `UnicodeEncodeError` and the provenance of surrogates.
// ---------------------------------------------------------------------------------------------------------------------------

/// Record each requested socket address and return a connection failure.
#[derive(Default)]
struct RecordingDialer(Mutex<Vec<(String, u16)>>);

impl Dial for RecordingDialer {
    fn dial(&self, host: &str, port: u16) -> Result<Box<dyn Wire>, TransportFailure> {
        self.0.lock().unwrap().push((host.to_owned(), port));
        Err(TransportFailure {
            phase: "connect",
            detail: "the test dialer refuses every connection".to_string(),
        })
    }
}

/// `[tag, value]` of a typed value of the service record.
fn typed(value: &Argument) -> (String, String) {
    let parts = list(value);
    (text_of(&parts[0]), text_of(&parts[1]))
}

fn service_exception(url: &str) -> (Argument, bool) {
    let dialer = RecordingDialer::default();
    let line = request_line("encode", OPERATION, url);
    let record = Argument::from(answer_with(
        line.as_bytes(),
        &FetchEnvironment::default(),
        &dialer,
    ));
    assert_eq!(kind_of(&record), "exception", "{}", record.repr());
    (
        member(&record, "exception").clone(),
        !dialer.0.into_inner().unwrap().is_empty(),
    )
}

fn assert_full_unicode_encode_error(exception: &Argument, object: &str, message: &str) {
    assert_eq!(text_of(member(exception, "type")), "UnicodeEncodeError");
    assert_eq!(text_of(member(exception, "module")), "builtins");
    assert_eq!(text_of(member(exception, "message")), message);
    let args = list(member(exception, "args"));
    let shown: Vec<(String, String)> = args.iter().map(typed).collect();
    assert_eq!(
        shown,
        vec![
            ("str".to_string(), "ascii".to_string()),
            ("str".to_string(), object.to_string()),
            ("int".to_string(), "5".to_string()),
            ("int".to_string(), "6".to_string()),
            ("str".to_string(), "ordinal not in range(128)".to_string()),
        ]
    );
    let attributes = member(exception, "attributes");
    for (name, expected) in [
        ("encoding", ("str", "ascii")),
        ("object", ("str", object)),
        ("start", ("int", "5")),
        ("end", ("int", "6")),
        ("reason", ("str", "ordinal not in range(128)")),
    ] {
        assert_eq!(
            typed(member(attributes, name)),
            (expected.0.to_string(), expected.1.to_string()),
            "attribute {name}"
        );
    }
}

#[test]
fn a_non_ascii_url_is_the_typed_unicode_encode_error_before_any_dial() {
    let (exception, dialed) = service_exception("https://example.test/\u{e9}");
    assert!(
        !dialed,
        "no connection is made before the request line is encoded"
    );
    assert_full_unicode_encode_error(
        &exception,
        "GET /\u{e9} HTTP/1.1",
        "'ascii' codec can't encode character '\\xe9' in position 5: ordinal not in range(128)",
    );
}

#[test]
fn a_genuine_private_use_url_character_is_not_reinterpreted_as_a_surrogate() {
    let (exception, dialed) = service_exception("https://example.test/\u{f0000}");
    assert!(!dialed);
    assert_full_unicode_encode_error(
        &exception,
        "GET /\u{f0000} HTTP/1.1",
        "'ascii' codec can't encode character '\\U000f0000' in position 5: ordinal not in range(128)",
    );
}

#[test]
fn a_python_text_with_a_lone_surrogate_is_carried_explicitly_and_keeps_both_kinds_apart() {
    let dialer = RecordingDialer::default();
    let environment = FetchEnvironment::default();
    let text = |points: &[u32]| Text::from_code_points(points.to_vec());
    let prefix: Vec<u32> = "https://example.test/".chars().map(u32::from).collect();
    let url = |tail: &[u32]| text(&[prefix.clone(), tail.to_vec()].concat());

    // a lone surrogate alone: the original's message names the surrogate
    let Err(FetchFailure::Raised(error)) =
        fetch_https_text_of(&url(&[0xDCFF]), &environment, &dialer)
    else {
        panic!("a lone surrogate cannot be encoded")
    };
    assert_eq!(
        error.message,
        "'ascii' codec can't encode character '\\udcff' in position 5: ordinal not in range(128)"
    );
    // a surrogate next to a genuine U+F0000: one run of two characters, each kept as what it is
    let Err(FetchFailure::Raised(error)) =
        fetch_https_text_of(&url(&[0xF0000, 0xDCFF]), &environment, &dialer)
    else {
        panic!("both characters cannot be encoded")
    };
    assert_eq!(
        error.message,
        "'ascii' codec can't encode characters in position 5-6: ordinal not in range(128)"
    );
    let ErrorValue::Scalar(upstream_runtime::http_direct::ErrorScalar::Text(object)) =
        &error.args[1]
    else {
        panic!("the second argument is the encoded text")
    };
    let mut expected: Vec<u32> = "GET /".chars().map(u32::from).collect();
    expected.extend_from_slice(&[0xF0000, 0xDCFF]);
    expected.extend(" HTTP/1.1".chars().map(u32::from));
    assert!(object.code_points().eq(expected));
    assert!(dialer.0.into_inner().unwrap().is_empty());
}
