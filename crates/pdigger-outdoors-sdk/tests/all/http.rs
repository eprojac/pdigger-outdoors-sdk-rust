//! Real HTTP: the usual transport, against a small server on this computer.

use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use pdigger_outdoors_sdk::testing::make_visit;
use pdigger_outdoors_sdk::transport::{Request, ReqwestTransport, Transport};
use pdigger_outdoors_sdk::{ClientOptions, ErrorCode, LiveQuery, Message, OutdoorsClient, Replay, Yard, blocking};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpSocket};

use crate::support::{error, read, yard_file};

/// A server that gives each connection the next of these replies, piece by piece, and closes it.
struct Server {
    url: String,
    /// The head of every request that came.
    seen: Arc<Mutex<Vec<String>>>,
}

impl Server {
    async fn start(replies: Vec<Vec<Vec<u8>>>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let seen: Arc<Mutex<Vec<String>>> = Arc::default();
        let noted = Arc::clone(&seen);
        tokio::spawn(async move {
            for reply in replies {
                let (mut connection, _) = listener.accept().await.unwrap();
                let mut head = Vec::new();
                while !head.ends_with(b"\r\n\r\n") {
                    head.push(connection.read_u8().await.unwrap());
                }
                noted.lock().unwrap().push(String::from_utf8(head).unwrap());
                for piece in &reply {
                    connection.write_all(piece).await.unwrap();
                    connection.flush().await.unwrap();
                    tokio::time::sleep(Duration::from_millis(2)).await;
                }
                if reply.is_empty() {
                    // it says nothing for as long as anybody waits
                    let _ = connection.read_u8().await;
                }
            }
        });
        Self { url, seen }
    }

    fn seen(&self, n: usize) -> String {
        self.seen.lock().unwrap()[n].clone()
    }
}

fn pieces<const N: usize>(pieces: [&str; N]) -> Vec<Vec<u8>> {
    pieces.into_iter().map(|piece| piece.as_bytes().to_vec()).collect()
}

fn whole(status: &str, more: &str, body: &str) -> Vec<Vec<u8>> {
    pieces([&format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n{more}\r\n{body}", body.len())])
}

fn options(url: &str) -> ClientOptions {
    ClientOptions::new().url(url).retries(0).timeout(Duration::from_secs(30)).stream_timeout(Duration::from_secs(30))
}

const CHUNKED: &str = "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";

#[tokio::test]
async fn requests_and_replies() {
    let root = r#"{"api": "pdigger-outdoors", "unit": {"id": "yard-unit"}}"#;
    let busy = r#"{"error": {"code": "too_many_requests", "message": "busy", "retry_ms": 1500}}"#;
    let server = Server::start(vec![
        whole("200 OK", "Content-Type: application/json\r\n", root),
        whole("200 OK", "X-OM3-Time: 2026-12-03T05:00:00Z\r\n", "jpeg"),
        whole("429 Too Many Requests", "", busy),
        pieces([CHUNKED, "5\r\n{\"api\r\n", "8\r\n\": \"x\"}\n\r\n", "0\r\n\r\n"]),
    ])
    .await;
    let unit = OutdoorsClient::new(options(&server.url).token("secret").header("X-Site", "north")).unwrap();
    assert_eq!(unit.api.get_root().await.unwrap().unit_id.as_deref(), Some("yard-unit"));
    let head = server.seen(0).to_lowercase();
    assert!(head.starts_with("get /api/v3/ http/1.1\r\n"), "{head}");
    let agent = format!("user-agent: pdigger-outdoors-sdk-rust/{}\r\n", pdigger_outdoors_sdk::VERSION);
    for line in ["accept: application/json\r\n", "authorization: bearer secret\r\n", "x-site: north\r\n", &agent] {
        assert!(head.contains(line), "{head}");
    }
    let picture = unit.api.get_stream_picture("cam a/b", "now").await.unwrap();
    assert_eq!(
        (&picture.jpeg[..], picture.time.unwrap().to_string().as_str()),
        (&b"jpeg"[..], "2026-12-03T05:00:00.000Z")
    );
    assert!(server.seen(1).starts_with("GET /api/v3/streams/cam%20a%2Fb/picture?at=now HTTP/1.1\r\n"));
    let busy = error(unit.api.get_root().await);
    assert_eq!((busy.code, busy.retry_ms, busy.status), (ErrorCode::TooManyRequests, Some(1500), Some(429)));
    assert_eq!(unit.api.get_root().await.unwrap().api.as_deref(), Some("x"));
}

#[tokio::test]
async fn what_can_go_wrong() {
    let server = Server::start(vec![
        whole("302 Found", "Location: /elsewhere\r\n", ""),
        pieces(["HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n{"]),
        pieces(["HTTP/1.1 404 Not Found\r\nContent-Length: 100\r\n\r\n{"]),
        pieces(["no HTTP\r\n\r\n"]),
        vec![],
    ])
    .await;
    let unit = OutdoorsClient::new(options(&server.url)).unwrap();
    // a redirect is not followed
    assert_eq!(error(unit.api.get_root().await).code, ErrorCode::Decode);
    let cut = error(unit.api.get_root().await);
    assert_eq!(cut.code, ErrorCode::Transport);
    assert!(cut.message.starts_with("getRoot: ") && std::error::Error::source(&cut).is_some(), "{cut}");
    let cut = error(unit.api.get_root().await);
    assert_eq!((cut.code, cut.status, cut.message.as_str()), (ErrorCode::NotFound, Some(404), "HTTP 404"));
    assert_eq!(error(unit.api.get_root().await).code, ErrorCode::Transport);
    let impatient = OutdoorsClient::new(options(&server.url).timeout(Duration::from_millis(300))).unwrap();
    assert_eq!(error(impatient.api.get_root().await).message, "getRoot: nothing came for 0.3 s");
    // nobody listens there, and nobody else can
    let nobody = TcpSocket::new_v4().unwrap();
    nobody.bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let url = format!("http://{}", nobody.local_addr().unwrap());
    let refused = error(OutdoorsClient::new(options(&url)).unwrap().api.get_root().await);
    assert_eq!(refused.code, ErrorCode::Transport);
    assert!(refused.message.matches(": ").count() >= 2, "{refused}");
}

#[tokio::test]
async fn a_live_stream_goes_on() {
    let event = |id: i64| {
        let data = format!(r#"{{"time":"2026-12-03T05:3{id}:00Z","kind":"stopped","visit":"v{id}"}}"#);
        let text = format!("id: {id}\nevent: event\ndata: {data}\n\n");
        format!("{:x}\r\n{text}\r\n", text.len())
    };
    let names = || whole("404 Not Found", "", "");
    let server =
        Server::start(vec![names(), pieces([CHUNKED, &event(1), &event(2)]), pieces([CHUNKED, &event(2), &event(3)])])
            .await;
    let unit = OutdoorsClient::new(options(&server.url).random(|| 0.0)).unwrap();
    let mut messages = unit.live(LiveQuery::new().kinds("event").since("-1h"));
    let mut seen = Vec::new();
    while seen.len() < 3 {
        let Message::Event(m) = messages.next().await.unwrap().unwrap() else { panic!() };
        seen.push(m.event.visit.clone().unwrap());
    }
    assert_eq!(seen, ["v1", "v2", "v3"]);
    assert!(server.seen(1).starts_with("GET /api/v3/live?kinds=event&since=-1h HTTP/1.1\r\n"));
    assert!(server.seen(2).starts_with("GET /api/v3/live?kinds=event HTTP/1.1\r\n"));
    let head = server.seen(2).to_lowercase();
    assert!(head.contains("last-event-id: 2\r\n") && head.contains("accept: text/event-stream\r\n"), "{head}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn without_async() {
    let recording = read(yard_file());
    let server = Server::start(vec![
        whole("200 OK", "", r#"{"unit": {"name": "Yard unit"}}"#),
        whole("307 Temporary Redirect", "Location: /moved/x.ndjson\r\n", ""),
        whole("200 OK", "", &recording),
        whole("500 Internal Server Error", "", ""),
    ])
    .await;
    let url = server.url.clone();
    let asked = std::thread::spawn(move || {
        let yard = blocking::Yard::new(options(&url)).unwrap();
        let name = yard.about().unwrap().unit_name;
        let replay = Replay::open(format!("{url}/x.ndjson")).unwrap();
        (name, replay.messages().len(), error(Replay::open(format!("{url}/y.ndjson"))).to_string())
    });
    let (name, messages, refused) = tokio::task::spawn_blocking(move || asked.join().unwrap()).await.unwrap();
    assert_eq!((name.as_deref(), messages), (Some("Yard unit"), 72));
    assert_eq!(refused, "HTTP 500 internal: HTTP 500");
    assert!(server.seen(2).starts_with("GET /moved/x.ndjson HTTP/1.1\r\n"));
}

/// A unit on threads of its own, for code that is not async. A live stream gives one visit and stays open; every other request
/// gets its reply at once. A connection that is not used for 0.1 s is closed, though no reply said so. It tells when a
/// connection has ended, of a live stream whether the client closed it.
fn unit_of_threads() -> (String, mpsc::Receiver<Option<bool>>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (tell, ended) = mpsc::channel();
    std::thread::spawn(move || {
        for connection in listener.incoming() {
            let (connection, tell) = (connection.unwrap(), tell.clone());
            std::thread::spawn(move || tell.send(answer(connection)));
        }
    });
    (url, ended)
}

fn answer(connection: std::net::TcpStream) -> Option<bool> {
    let limit = |ms| connection.set_read_timeout(Some(Duration::from_millis(ms))).unwrap();
    limit(100);
    let mut requests =
        BufReader::new(&connection).lines().map_while(Result::ok).filter(|line| line.contains("HTTP/1.1"));
    let live = requests.find(|request| {
        let live = request.contains("/live");
        if !live {
            (&connection).write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 13\r\n\r\n{\"items\": []}").unwrap();
        }
        live
    });
    live?;
    let hello = "event: hello\ndata: {\"boot\": \"b\", \"id\": 1}\n\n";
    let visit = json!({"change": "closed", "visit": make_visit(json!({"id": "v1"}))});
    let text = format!("{hello}id: 2\nevent: visit\ndata: {visit}\n\n");
    let chunk = format!("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{:x}\r\n{text}\r\n", text.len());
    (&connection).write_all(chunk.as_bytes()).unwrap();
    limit(5000);
    let end = std::io::copy(&mut &connection, &mut std::io::sink());
    Some(!end.is_err_and(|error| matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut)))
}

/// Whether the client closed the next live stream that ends.
fn closed(ended: &mpsc::Receiver<Option<bool>>) -> bool {
    ended.iter().find_map(|end| end).unwrap()
}

/// Also when nothing else is asked for after it.
#[test]
fn a_stream_that_is_dropped_closes_without_async() {
    let (url, ended) = unit_of_threads();
    let yard = blocking::Yard::new(options(&url)).unwrap();
    for _ in 0..2 {
        let mut follow = yard.follow(());
        assert_eq!(follow.next().unwrap().unwrap().id(), "v1");
        drop(follow);
        assert!(closed(&ended));
    }
}

#[tokio::test]
async fn a_stream_that_is_dropped_closes() {
    let (url, ended) = unit_of_threads();
    let unit = OutdoorsClient::new(options(&url)).unwrap();
    let mut messages = unit.live(());
    assert_eq!(messages.next().await.unwrap().unwrap().kind(), "visit");
    drop(messages);
    assert!(tokio::task::spawn_blocking(move || closed(&ended)).await.unwrap());
}

/// The unit may close a connection while nobody asks for anything: the next call takes another one.
#[test]
fn a_connection_that_the_unit_closed_is_not_used_again() {
    let (url, ended) = unit_of_threads();
    let yard = blocking::Yard::new(options(&url)).unwrap();
    for _ in 0..3 {
        assert!(yard.places().unwrap().is_empty());
        assert_eq!(ended.recv().unwrap(), None);
        std::thread::sleep(Duration::from_millis(300));
    }
}

/// Its calls panic there; its end, and the end of what it gave, do not.
#[tokio::test]
async fn a_yard_of_the_other_kind_may_end_in_async_code() {
    let (url, ended) = unit_of_threads();
    let of_that_kind = move || {
        let yard = blocking::Yard::new(options(&url)).unwrap();
        let mut follow = yard.follow(());
        follow.next().unwrap().unwrap();
        (yard, follow)
    };
    let (yard, follow) = tokio::task::spawn_blocking(of_that_kind).await.unwrap();
    drop(yard);
    drop(follow);
    assert!(tokio::task::spawn_blocking(move || closed(&ended)).await.unwrap());
}

#[tokio::test]
async fn a_transport_is_shared() {
    let server =
        Server::start(vec![whole("200 OK", "", "{}"), whole("200 OK", "", "{}"), whole("204 x", "", "")]).await;
    let transport = ReqwestTransport::new().unwrap();
    assert!(format!("{transport:?}").starts_with("ReqwestTransport"));
    for _ in 0..2 {
        Yard::new(options(&server.url).transport(transport.clone())).unwrap().about().await.unwrap();
    }
    let send = async |url: &str| transport.send(Request::new(url, Default::default())).await;
    let said = format!("{:?}", send(&server.url).await.unwrap());
    assert!(said.starts_with("Response { status: 204, ") && said.ends_with(", body: Body }"), "{said}");
    assert_eq!(error(send("no address").await).code, ErrorCode::Transport);
}
