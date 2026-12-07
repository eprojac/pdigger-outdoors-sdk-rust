//! The flow vectors (SDK-DESIGN.md, 9.4): what is asked for, waited and given, by simple and by advanced mode.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::future::BoxFuture;
use futures::stream;
use pdigger_outdoors_sdk::transport::{Body, Headers, Request, Response, Transport};
use pdigger_outdoors_sdk::{
    AsyncStream, ClientOptions, CountsQuery, ErrorCode, ExportQuery, FollowQuery, FramesQuery, LiveQuery, NowQuery,
    OutdoorsClient, OutdoorsError, RecordQuery, Result, SaveQuery, Saved, VisitsQuery, WatchQuery, Yard,
};
use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::support::{Args, Folder, assert_same, items, load, read};

/// A unit that answers from a script: the requests it expects, one after the other, and what it says to each.
#[derive(Clone)]
pub struct Script {
    exchanges: Arc<Vec<Value>>,
    played: Arc<Mutex<Played>>,
    ended: Arc<Notify>,
}

#[derive(Default)]
struct Played {
    at: usize,
    /// What was asked for that the script did not expect.
    wrong: Vec<String>,
}

impl Script {
    pub fn new(exchanges: &Value) -> Self {
        Self { exchanges: Arc::new(items(exchanges).to_vec()), played: Arc::default(), ended: Arc::default() }
    }

    fn answer(&self, request: &Request) -> Option<Result<Response>> {
        let got = asked(request);
        let mut played = self.played.lock().unwrap();
        let step = self.exchanges.get(played.at)?;
        played.at += 1;
        if got != step["request"] {
            let words = format!("exchange {}: expected {}, got {got}", played.at, step["request"]);
            played.wrong.push(words);
        }
        Some(reply(&step["reply"]))
    }
}

fn reply(reply: &Value) -> Result<Response> {
    let broke = |words: &str| OutdoorsError::new(ErrorCode::Transport, words);
    if reply["error"] == "connect" {
        return Err(broke("connection refused"));
    }
    let headers = reply["headers"].as_object().into_iter().flatten();
    let headers: Headers = headers.map(|(name, value)| (name.as_str(), value.as_str().unwrap())).collect();
    let Some(chunks) = reply["chunks"].as_array() else {
        let status = reply["status"].as_u64().unwrap_or(200) as u16;
        return Ok(Response::new(status, headers, Body::of_bytes(reply["json"].to_string())));
    };
    let mut pieces: Vec<Result<_>> = chunks.iter().map(|c| Ok(c.as_str().unwrap().to_owned().into())).collect();
    if reply["end"] == "break" {
        pieces.push(Err(broke("the connection broke")));
    }
    Ok(Response::new(200, headers, Body::of_pieces(stream::iter(pieces))))
}

impl Transport for Script {
    fn send(&self, request: Request) -> BoxFuture<'static, Result<Response>> {
        let script = self.clone();
        Box::pin(async move {
            match script.answer(&request) {
                Some(reply) => reply,
                None => {
                    script.ended.notify_one();
                    std::future::pending().await
                }
            }
        })
    }
}

/// A request as scripts write it: the path, the parameters, and where a log is resumed.
fn asked(request: &Request) -> Value {
    let url = reqwest::Url::parse(&request.url).unwrap();
    let query: serde_json::Map<String, Value> =
        url.query_pairs().map(|(name, value)| (name.into_owned(), value.into_owned().into())).collect();
    let mut asked = json!({"path": percent_decoded(url.path()), "query": query});
    if let Some(id) = request.headers.get("Last-Event-ID") {
        asked["last_event_id"] = id.into();
    }
    asked
}

fn percent_decoded(text: &str) -> String {
    let as_query = format!("http://x/?x={}", text.replace('+', "%2B"));
    reqwest::Url::parse(&as_query).unwrap().query_pairs().next().unwrap().1.into_owned()
}

/// What a flow gives.
#[derive(Clone, Default)]
struct Out(Arc<Mutex<Vec<Value>>>);

impl Out {
    /// The first line of what an item says.
    fn say(&self, text: &str) {
        self.0.lock().unwrap().push(text.lines().next().unwrap_or_default().into());
    }

    async fn drain<T: Send + 'static>(&self, mut stream: AsyncStream<T>, say: fn(&T) -> String) -> Result<()> {
        while let Some(item) = stream.next().await {
            self.say(&say(&item?));
        }
        Ok(())
    }

    /// A file that was written: its lines as objects, and what the SDK says about it.
    fn saved(&self, saved: &Saved) {
        let mut out = self.0.lock().unwrap();
        for line in read(&saved.path).lines() {
            let mut line: Value = serde_json::from_str(line).unwrap();
            if let Some(made) = line["recorded_from"].as_str().map(str::to_owned) {
                line["recorded_from"] = made.split(" by ").next().into();
            }
            out.push(line);
        }
        out.push(saved.describe().replace(&saved.path, "PATH").into());
    }
}

fn follow_query(args: &Args<'_>) -> FollowQuery {
    FollowQuery {
        place: args.text("place"),
        stream: args.text("stream"),
        kind: args.text("kind"),
        zone: args.text("zone"),
        since: args.when("since"),
        max_reconnects: None,
    }
}

async fn simple(yard: Yard, call: &str, args: Args<'_>, out: &Out) -> Result<()> {
    let now = NowQuery { place: args.text("place"), kind: args.text("kind") };
    match call {
        "follow" => out.drain(yard.follow(follow_query(&args)), |report| report.describe()).await?,
        "watch" => out.drain(yard.watch(now), |now| now.describe()).await?,
        "visits" => {
            let query = VisitsQuery {
                place: args.text("place"),
                stream: args.text("stream"),
                kind: args.text("kind"),
                since: args.when("since"),
                until: args.when("until"),
                last: args.text("last"),
                day: args.text("day"),
                type_: args.text("type"),
                load: args.text("load"),
                zone: args.text("zone"),
                state: args.text("state"),
                complete: args.flag("complete"),
                min_s: args.number("min_s"),
                limit: args.whole("limit"),
            };
            yard.visits(query).await?.iter().for_each(|report| out.say(&report.describe()));
        }
        "counts" => {
            let query = CountsQuery {
                place: args.text("place"),
                zone: args.text("zone"),
                min_s: args.number("min_s"),
                last: args.text("last"),
                bucket: args.text("bucket"),
                ..CountsQuery::default()
            };
            out.say(&yard.counts(query).await?.describe());
        }
        "now" => out.say(&yard.now(now).await?.describe()),
        "at" => out.say(&yard.at(args.when("time").unwrap(), now).await?.describe()),
        "about" => out.say(&yard.about().await?.describe()),
        "save" => {
            let folder = Folder::new();
            let (place, since, kinds) = (args.text("place"), args.when("since"), args.kinds("kinds"));
            let query = SaveQuery { place, since, kinds, ..SaveQuery::default() };
            out.saved(&yard.save(folder.path("x.ndjson"), query).await?);
        }
        _ => panic!("{call}"),
    }
    Ok(())
}

async fn advanced(client: OutdoorsClient, call: &str, args: Args<'_>, out: &Out) -> Result<()> {
    let (place, stream, kinds) = (args.text("place"), args.text("stream"), args.kinds("kinds"));
    let (since, resume) = (args.when("since"), args.flag("resume"));
    let max_reconnects = args.whole("max_reconnects").map(|n| n as u32);
    let folder = Folder::new();
    match call {
        "follow" => {
            // advanced mode follows everything unless told otherwise, simple mode only vehicles
            let kind = args.text("kind").or(Some("vehicle".to_owned()));
            let query = FollowQuery { kind, ..follow_query(&args) };
            out.drain(client.follow(query), |report| report.describe()).await?;
        }
        "watch" => {
            let query = WatchQuery { kind: args.text("kind"), stream };
            out.drain(client.watch(&place.unwrap(), query), |now| now.describe()).await?;
        }
        "live" => {
            let last_id = args.whole("last_id").map(|id| id as i64);
            let query = LiveQuery { place, stream, kinds, since, last_id, resume, max_reconnects };
            out.drain(client.live(query), |message| message.describe()).await?;
        }
        "frames" => {
            let query = FramesQuery { since, layers: None, every: args.number("every"), resume, max_reconnects };
            let say = |frame: &pdigger_outdoors_sdk::Frame| {
                format!("frame {} {}", frame.g, frame.to_value()["time"].as_str().unwrap())
            };
            out.drain(client.streams.frames(&stream.unwrap(), query), say).await?;
        }
        "save" => {
            let query = ExportQuery { place, since, until: None, kinds };
            out.saved(&client.save(folder.path("x.ndjson"), query).await?);
        }
        "record" => {
            let messages = args.whole("messages");
            let query = RecordQuery { seconds: None, messages, place, stream, kinds, since };
            out.saved(&client.record(folder.path("x.ndjson"), query).await?);
        }
        _ => panic!("{call}"),
    }
    Ok(())
}

/// Plays a script.
pub async fn run(vector: &Value, in_simple_mode: bool) -> Value {
    let script = Script::new(&vector["exchanges"]);
    let waits: Arc<Mutex<Vec<f64>>> = Arc::default();
    let noted = Arc::clone(&waits);
    let sleep = move |wait: Duration| {
        noted.lock().unwrap().push(wait.as_secs_f64());
        std::future::ready(())
    };
    // no luck: every wait is the longest it may be
    let mut options = ClientOptions::new().url("http://unit").transport(script.clone()).sleep(sleep).random(|| 1.0);
    if let Some(retries) = vector["client"]["retries"].as_u64() {
        options = options.retries(retries as u32);
    }
    let (call, args, out) = (vector["call"].as_str().unwrap(), Args(&vector["args"]), Out::default());
    let flow = async {
        match in_simple_mode {
            true => simple(Yard::new(options)?, call, args, &out).await,
            false => advanced(OutdoorsClient::new(options)?, call, args, &out).await,
        }
    };
    let end = tokio::select! {
        biased;
        done = flow => done.map_or_else(|error| json!({"code": error.code.as_str()}), |()| "done".into()),
        () = script.ended.notified() => "script".into(),
    };
    let played = script.played.lock().unwrap();
    let waits: Vec<f64> = waits.lock().unwrap().iter().map(|wait| (wait * 1e6).round() / 1e6).collect();
    let items = out.0.lock().unwrap().clone();
    json!({"items": items, "waits": waits, "requests": played.at, "end": end, "wrong": played.wrong})
}

#[tokio::test]
async fn flows() {
    let flows = load("vectors/flows.json");
    for vector in items(&flows) {
        let (name, call) = (vector["name"].as_str().unwrap(), vector["call"].as_str().unwrap());
        let only_advanced = matches!(call, "frames" | "live" | "record");
        if !only_advanced {
            assert_same(&run(vector, true).await, &vector["expect"], name);
        }
        if only_advanced || matches!(call, "follow" | "watch" | "save") {
            assert_same(&run(vector, false).await, &vector["expect"], name);
        }
    }
    assert!(items(&flows).len() >= 45);
}

#[tokio::test]
async fn a_script_notes_what_it_did_not_expect() {
    let exchange = json!({"request": {"path": "/api/v3/x", "query": {}}, "reply": {"status": 200, "json": {}}});
    let got = run(&json!({"call": "about", "exchanges": [exchange]}), true).await;
    let wanted = r#"exchange 1: expected {"path":"/api/v3/x","query":{}}, got {"path":"/api/v3/","query":{}}"#;
    assert_eq!(got["wrong"], json!([wanted]));
}
