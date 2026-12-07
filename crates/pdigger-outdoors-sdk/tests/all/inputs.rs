//! The shared vectors of `inputs.json` read from the outside: what a request carries, and what the fake unit answers.
//! (`secrets`, `scrub` and `recording_addresses` are read by the tests of `settings.rs` and `recording.rs`.)

use futures::StreamExt;
use pdigger_outdoors_sdk::testing::FakeUnit;
use pdigger_outdoors_sdk::transport::{Headers, Request, Transport};
use pdigger_outdoors_sdk::{OutdoorsClient, read_recording};
use serde_json::Value;

use crate::support::{error, fixture, load};

#[tokio::test]
async fn what_a_request_carries() {
    let inputs = load("vectors/inputs.json");
    let cases = inputs["headers"].as_array().unwrap();
    assert_eq!(cases.len(), 17);
    for case in cases {
        let fake = FakeUnit::new();
        let mut options = fake.options();
        if let Some(token) = case["token"].as_str() {
            options = options.token(token);
        }
        for (name, value) in case["headers"].as_object().into_iter().flatten() {
            options = options.header(name, value.as_str().unwrap());
        }
        let made = OutdoorsClient::new(options);
        if let Some(code) = case["code"].as_str() {
            let refused = error(made);
            let said = (refused.code.as_str(), refused.field.as_deref(), refused.message.as_str());
            assert_eq!(said, (code, case["field"].as_str(), case["message"].as_str().unwrap()), "{case}");
            continue;
        }
        made.unwrap().api.get_health().await.unwrap();
        let requests = fake.requests();
        assert_eq!(requests.len(), 1);
        for name in ["authorization", "x-key"] {
            assert_eq!(requests[0].headers.get(name), case["sent"][name].as_str(), "{case}: {name}");
        }
    }
}

#[tokio::test]
async fn what_the_fake_answers() {
    let inputs = load("vectors/inputs.json");
    let cases = inputs["fake"].as_array().unwrap();
    assert_eq!(cases.len(), 18);
    for case in cases {
        let fake = match case["recording"].as_str() {
            Some(name) => FakeUnit::of(read_recording(fixture(&format!("recordings/{name}"))).unwrap()),
            None => FakeUnit::new(),
        };
        let query = case["query"].as_str().unwrap();
        let request = Request::new(format!("http://fake/api/v3{query}"), Headers::default());
        let mut reply = fake.send(request).await.unwrap();
        let mut body = Vec::new();
        while let Some(piece) = reply.body.next().await {
            body.extend_from_slice(&piece.unwrap());
        }
        let got: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(Some(u64::from(reply.status)), case["status"].as_u64(), "{query}: {got}");
        for (key, said) in [("code", &got["error"]["code"]), ("field", &got["error"]["field"])] {
            if let Some(wanted) = case.get(key) {
                assert_eq!(said, wanted, "{query}: {key}");
            }
        }
        for key in ["points", "items"] {
            if let Some(wanted) = case[key].as_u64() {
                assert_eq!(got[key].as_array().map(|all| all.len() as u64), Some(wanted), "{query}: {key}");
            }
        }
        for key in ["from", "to"] {
            if let Some(wanted) = case.get(key) {
                assert_eq!(&got[key], wanted, "{query}: {key}");
            }
        }
    }
}
