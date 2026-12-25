//! Owned-peer contracts for direct HTTP, request scope and the JSONL command.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream};
use std::os::fd::{FromRawFd, OwnedFd};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use upstream_runtime::http_direct::jsonl::{answer_with, OPERATION};
use upstream_runtime::http_direct::{
    fetch_http_direct_text_with, FetchFailure, ProxyEnvironment, UreqDialer,
};
use upstream_runtime::tagged::{Argument, ArgumentMap};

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

// ---------------------------------------------------------------------------------------------------------------------------
// The owned loopback peer: it reads one request head per connection, records it, sends the planned response, then closes (or lingers).
// ---------------------------------------------------------------------------------------------------------------------------

/// What the peer sends for one request.
#[derive(Clone)]
struct Reply {
    pieces: Vec<Vec<u8>>,
    pause_between_pieces: Duration,
    /// Keep the connection open after the last piece until the test releases it (the peer never closes first).
    linger: bool,
}

impl Reply {
    fn raw(bytes: &[u8]) -> Reply {
        Reply {
            pieces: if bytes.is_empty() {
                Vec::new()
            } else {
                vec![bytes.to_vec()]
            },
            pause_between_pieces: Duration::ZERO,
            linger: false,
        }
    }
}

struct Peer {
    base: String,
    /// Connections that carried no complete request head (the test's own wake-up connection at `finish`, an aborted client).
    cleanup_connections: Arc<AtomicUsize>,
    requests: Arc<Mutex<Vec<Vec<u8>>>>,
    release: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    address: String,
    thread: Option<std::thread::JoinHandle<()>>,
}

fn read_request_head(stream: &mut TcpStream) -> Option<Vec<u8>> {
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let mut head = Vec::new();
    let mut chunk = [0u8; 4096];
    while !head.windows(4).any(|window| window == b"\r\n\r\n") {
        let count = stream.read(&mut chunk).ok()?;
        if count == 0 {
            return None;
        }
        head.extend_from_slice(&chunk[..count]);
        assert!(head.len() <= 65536, "peer request head bound exceeded");
    }
    Some(head)
}

impl Peer {
    fn start(replies: Vec<Reply>) -> Peer {
        let listener = TcpListener::bind("127.0.0.1:0").expect("owned loopback listener");
        let address = listener.local_addr().expect("address").to_string();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let release = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let cleanup_connections = Arc::new(AtomicUsize::new(0));
        let thread = {
            let (requests, release, stop, cleanup) = (
                requests.clone(),
                release.clone(),
                stop.clone(),
                cleanup_connections.clone(),
            );
            std::thread::spawn(move || {
                for incoming in listener.incoming() {
                    if stop.load(Ordering::SeqCst) {
                        cleanup.fetch_add(1, Ordering::SeqCst);
                        return;
                    }
                    let Ok(mut stream) = incoming else { continue };
                    let Some(head) = read_request_head(&mut stream) else {
                        cleanup.fetch_add(1, Ordering::SeqCst);
                        continue;
                    };
                    let index = {
                        let mut seen = requests.lock().unwrap();
                        seen.push(head);
                        seen.len() - 1
                    };
                    let reply = &replies[index.min(replies.len() - 1)];
                    for (at, piece) in reply.pieces.iter().enumerate() {
                        if at > 0 {
                            std::thread::sleep(reply.pause_between_pieces);
                        }
                        let _ = stream.write_all(piece);
                        let _ = stream.flush();
                    }
                    if reply.linger {
                        for _ in 0..3000 {
                            if release.load(Ordering::SeqCst) {
                                break;
                            }
                            std::thread::sleep(Duration::from_millis(10));
                        }
                    }
                }
            })
        };
        Peer {
            base: format!("http://{address}"),
            cleanup_connections,
            address,
            requests,
            release,
            stop,
            thread: Some(thread),
        }
    }

    fn raw(responses: &[&[u8]]) -> Peer {
        Peer::start(responses.iter().map(|bytes| Reply::raw(bytes)).collect())
    }

    fn requests(&self) -> Vec<Vec<u8>> {
        self.requests.lock().unwrap().clone()
    }

    fn finish(self) -> Vec<Vec<u8>> {
        self.finish_counting_cleanup().0
    }

    /// The request-bearing requests, and how many connections carried none (distinct from the request count).
    fn finish_counting_cleanup(mut self) -> (Vec<Vec<u8>>, usize) {
        self.release.store(true, Ordering::SeqCst);
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(&self.address);
        if let Some(thread) = self.thread.take() {
            thread.join().expect("peer thread");
        }
        (
            self.requests(),
            self.cleanup_connections.load(Ordering::SeqCst),
        )
    }
}

// ---------------------------------------------------------------------------------------------------------------------------
// Driving the production JSON service.
// ---------------------------------------------------------------------------------------------------------------------------

fn no_proxies() -> ProxyEnvironment {
    ProxyEnvironment::from_pairs(Vec::new())
}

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

fn ask(line: &str) -> Argument {
    Argument::from(answer_with(
        line.as_bytes(),
        &no_proxies(),
        &UreqDialer::new(),
    ))
}

fn ask_url(id: &str, url: &str) -> Argument {
    ask(&request_line(id, OPERATION, url))
}

// ---------------------------------------------------------------------------------------------------------------------------
// The typed API.
// ---------------------------------------------------------------------------------------------------------------------------

#[test]
fn the_typed_api_returns_text_and_the_exception_chain() {
    let peer = Peer::raw(&[b"HTTP/1.1 200 OK\r\nContent-Length: 7\r\n\r\na\r\nb\rc\n"]);
    let text = fetch_http_direct_text_with(
        &format!("{}/x", peer.base),
        &no_proxies(),
        &UreqDialer::new(),
    )
    .expect("text");
    assert_eq!(text, "a\r\nb\rc\n");
    peer.finish();

    let peer = Peer::raw(&[
        b"HTTP/1.1 404 Caf\xe9\r\nContent-Length: 10\r\nConnection: close\r\n\r\nerror-body",
    ]);
    let url = format!("{}/x", peer.base);
    let Err(FetchFailure::Raised(error)) =
        fetch_http_direct_text_with(&url, &no_proxies(), &UreqDialer::new())
    else {
        panic!("expected HTTPError");
    };
    assert_eq!((error.class(), error.module), ("HTTPError", "urllib.error"));
    assert_eq!(error.message, "HTTP Error 404: Caf\u{e9}");
    assert_eq!(
        error.http_headers.as_deref(),
        Some(
            &[
                ("Content-Length".to_string(), "10".to_string()),
                ("Connection".to_string(), "close".to_string())
            ][..]
        )
    );
    peer.finish();
}

#[test]
fn a_redirect_chain_follows_location_and_keeps_the_wire_shape() {
    let peer = Peer::raw(&[
        b"HTTP/1.1 301 Moved\r\nURI: /by-uri\r\nContent-Length: 0\r\n\r\n",
        b"HTTP/1.1 307 Again\r\nLocation: /a b/\xe9?q=1\r\nContent-Length: 0\r\n\r\n",
        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok",
    ]);
    let url = format!("{}/start", peer.base);
    let text = fetch_http_direct_text_with(&url, &no_proxies(), &UreqDialer::new()).expect("text");
    assert_eq!(text, "ok");
    let wire = peer.finish();
    let lines: Vec<String> = wire
        .iter()
        .map(|head| {
            String::from_utf8_lossy(head)
                .lines()
                .next()
                .unwrap()
                .to_string()
        })
        .collect();
    assert_eq!(
        lines,
        [
            "GET /start HTTP/1.1",
            "GET /by-uri HTTP/1.1",
            "GET /a%20b/%E9?q=1 HTTP/1.1"
        ]
    );
}

// ---------------------------------------------------------------------------------------------------------------------------
// Scope boundaries: named refusals, never guesses and never Python.
// ---------------------------------------------------------------------------------------------------------------------------

fn kind_of(record: &Argument) -> String {
    text_of(member(record, "kind"))
}

#[test]
fn other_schemes_urls_and_proxies_are_refused_by_name() {
    for url in [
        "https://127.0.0.1:9/x",
        "file:///etc/hostname",
        "ftp://127.0.0.1/x",
        "data:text/plain,hi",
    ] {
        let record = ask_url("scheme", url);
        assert_eq!(kind_of(&record), "out_of_scope", "{url}");
        assert_eq!(text_of(member(&record, "boundary")), "scheme");
    }
    // a URL without a scheme is a ValueError of urllib's Request, as in the original
    let record = ask_url("noscheme", "no-scheme/x");
    assert_eq!(kind_of(&record), "exception");
    assert_eq!(
        text_of(member(member(&record, "exception"), "message")),
        "unknown url type: 'no-scheme/x'"
    );
    // a non-str URL
    let mut row = ArgumentMap::new();
    row.set("id", Argument::str("nonstr"));
    row.set("operation", Argument::str(OPERATION));
    row.set(
        "args_dto",
        Argument::List(vec![
            Argument::str("list"),
            Argument::List(vec![Argument::List(vec![
                Argument::str("bytes"),
                Argument::str("6162"),
            ])]),
        ]),
    );
    let record = ask(&Argument::Dict(row).dumps_ascii().unwrap());
    assert_eq!(kind_of(&record), "out_of_scope");
    assert_eq!(text_of(member(&record, "boundary")), "non_str_url");
    // an http proxy in the environment is refused, not bypassed
    let proxied = ProxyEnvironment::from_pairs([(
        "http_proxy".to_string(),
        "http://127.0.0.1:9".to_string(),
    )]);
    let line = request_line("proxy", OPERATION, "http://127.0.0.1:9/x");
    let record = Argument::from(answer_with(line.as_bytes(), &proxied, &UreqDialer::new()));
    assert_eq!(kind_of(&record), "out_of_scope");
    assert_eq!(text_of(member(&record, "boundary")), "proxy_environment");
}

#[test]
fn a_redirect_out_of_scope_is_refused_after_the_first_connection() {
    let peer = Peer::raw(&[
        b"HTTP/1.1 302 Found\r\nLocation: https://127.0.0.1:9/z\r\nContent-Length: 0\r\n\r\n",
    ]);
    let record = ask_url("to-https", &format!("{}/x", peer.base));
    assert_eq!(kind_of(&record), "out_of_scope");
    assert_eq!(text_of(member(&record, "boundary")), "scheme");
    assert_eq!(peer.finish().len(), 1);

    let peer = Peer::raw(&[
        b"HTTP/1.1 302 Found\r\nLocation: file:///etc/hostname\r\nContent-Length: 0\r\n\r\n",
    ]);
    let record = ask_url("to-file", &format!("{}/x", peer.base));
    assert_eq!(kind_of(&record), "exception");
    let error = member(&record, "exception");
    assert_eq!(text_of(member(error, "type")), "HTTPError");
    assert_eq!(
        text_of(member(error, "message")),
        "HTTP Error 302: Found - Redirection to url 'file:///etc/hostname' is not allowed"
    );
    peer.finish();
}

#[test]
fn bad_requests_fail_explicitly() {
    let record = ask("not json");
    assert_eq!(text_of(member(&record, "type")), "RequestError");
    let record = ask(&request_line(
        "op",
        "resolve_torch_pin.fetch",
        "http://127.0.0.1:9/x",
    ));
    assert_eq!(text_of(member(&record, "type")), "RequestError");
    assert!(text_of(member(&record, "message")).contains("operation must be"));
    let record = ask(&format!(
        r#"{{"id":"none","operation":"{OPERATION}","args_dto":["list",[]]}}"#
    ));
    assert_eq!(text_of(member(&record, "type")), "RequestError");
    assert!(text_of(member(&record, "message")).contains("exactly one argument"));
}

#[test]
fn a_refused_connection_is_a_transport_failure_not_a_python_exception() {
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
    let record = ask_url("refused", &format!("http://{address}/x"));
    drop(reservation);
    assert_eq!(kind_of(&record), "transport_failure");
    assert_eq!(text_of(member(&record, "phase")), "connect");
}

// ---------------------------------------------------------------------------------------------------------------------------
// Buffering, progress and end of stream on the real transport.
// ---------------------------------------------------------------------------------------------------------------------------

#[test]
fn a_response_in_small_delayed_pieces_is_assembled() {
    let whole: Vec<u8> =
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nX-Split: a\r\n b\r\n\r\n5;ext=1\r\nhel"
            .to_vec();
    let mut pieces: Vec<Vec<u8>> = whole.chunks(7).map(<[u8]>::to_vec).collect();
    pieces.push(b"lo\r\n4\r\n \xe2\x82\xac\r\n0\r\nT: v\r\n\r\n".to_vec());
    let peer = Peer::start(vec![Reply {
        pieces,
        pause_between_pieces: Duration::from_millis(5),
        linger: false,
    }]);
    let text = fetch_http_direct_text_with(
        &format!("{}/x", peer.base),
        &no_proxies(),
        &UreqDialer::new(),
    )
    .expect("text");
    assert_eq!(text, "hello \u{20ac}");
    peer.finish();
}

#[test]
fn a_declared_length_ends_the_body_without_waiting_for_the_peer_to_close() {
    // The peer keeps the connection open until released: a reader that read to end of stream would not return until the 20 s socket timeout.
    for response in [
        &b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello"[..],
        &b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n"[..],
    ] {
        let peer = Peer::start(vec![Reply {
            pieces: vec![response.to_vec()],
            pause_between_pieces: Duration::ZERO,
            linger: true,
        }]);
        let outcome = fetch_http_direct_text_with(
            &format!("{}/x", peer.base),
            &no_proxies(),
            &UreqDialer::new(),
        );
        assert_eq!(outcome.expect("text"), "hello");
        peer.finish();
    }
}

// ---------------------------------------------------------------------------------------------------------------------------
// The production sources hold no baseline data and no way around the component.
// ---------------------------------------------------------------------------------------------------------------------------

#[test]
fn production_sources_hold_no_saved_data_or_python_route() {
    let directory = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let files: Vec<PathBuf> = std::fs::read_dir(directory.join("http_direct"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert!(files.len() >= 12);
    for file in files {
        let source = std::fs::read_to_string(&file).unwrap();
        // the unit-test modules inside a file are the test plane; only the production part is scanned
        let production = source.split("#[cfg(test)]").next().unwrap();
        for forbidden in [
            "fetch-http-0",
            "cases.json",
            "R35_FETCH_HTTP",
            "std::process::Command",
            "python3",
            "canonical_reason",
            "std::net::TcpListener",
            "get_json_bytes",
        ] {
            assert!(
                !production.contains(forbidden),
                "{} holds {forbidden}",
                file.display()
            );
        }
    }
}
