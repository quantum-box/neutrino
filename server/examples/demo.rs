//! Makes people on a local server that runs with SMS=log, for trying the app.
//!
//!   cargo run --example demo -- <file with the server's log> join haru はる 08000000002
//!   cargo run --example demo -- <log> again 08000000002         # has lost everything, asks to begin again
//!   cargo run --example demo -- <log> code 08000000002          # sends a code and prints it
//!
//! `join` prints the token, the user id and the recovery code, as JSON.

use serde_json::{json, Value};

const BASE: &str = "http://127.0.0.1:8787";

fn keys_ask(request: Value) -> Value {
    serde_json::from_str(&keys::ffi::call(&request.to_string())).unwrap()
}

async fn post(path: &str, body: Value) -> Result<Value, Box<dyn std::error::Error>> {
    let reply = reqwest::Client::new().post(format!("{BASE}{path}")).json(&body).send().await?;
    let (status, value): (_, Value) = (reply.status(), reply.json().await?);
    if status.is_success() { Ok(value) } else { Err(format!("{path}: {status} {value}").into()) }
}

/// The code, and what to send along with it.
async fn code(log: &str, number: &str) -> Result<(String, Value), Box<dyn std::error::Error>> {
    let sent = post("/v1/phone", json!({ "phone": number })).await?;
    let number = chat_server::phone(number).ok_or("not a mobile number")?;
    let mark = format!("the code for {number} is ");
    let text = std::fs::read_to_string(log)?;
    let at = text.rfind(&mark).ok_or("no code in the log")? + mark.len();
    let code = &text[at..at + 6];
    Ok((code.to_owned(), json!({ "request": sent["request"], "code": code })))
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match &args.iter().map(|a| &**a).collect::<Vec<_>>()[..] {
        [log, "code", number] => println!("{}", code(log, number).await?.0),
        [log, "again", number] => {
            let (_, answer) = code(log, number).await?;
            let ticket = post("/v1/phone/check", answer).await?;
            let device = keys_ask(json!({ "op": "device" }));
            let signed = keys_ask(json!({ "op": "sign_in", "device": device["secret"], "ticket": ticket["ticket"] }));
            let session = post("/v1/signin", json!({
                "ticket": ticket["ticket"], "device": device["public"], "device_name": "demo", "signature": signed["signature"],
            }))
            .await?;
            let made = keys_ask(json!({ "op": "person", "account": ticket["account"], "device": device["secret"] }));
            let reply = reqwest::Client::new()
                .post(format!("{BASE}/v1/restart"))
                .bearer_auth(session["token"].as_str().unwrap_or_default())
                .json(&json!({ "list": made["mine"]["list"], "sealed": made["recovery"]["sealed"] }))
                .send()
                .await?
                .error_for_status()?;
            reply.bytes().await?;
            println!("{}", json!({ "token": session["token"], "id": session["user"]["id"] }));
        }
        [log, "join", handle, name, number] => {
            let (_, answer) = code(log, number).await?;
            let ticket = post("/v1/phone/check", answer).await?;
            let device = keys_ask(json!({ "op": "device" }));
            let made = keys_ask(json!({ "op": "person", "account": ticket["account"], "device": device["secret"] }));
            let signed = keys_ask(json!({ "op": "sign_in", "device": device["secret"], "ticket": ticket["ticket"] }));
            let session = post("/v1/signup", json!({
                "ticket": ticket["ticket"], "handle": handle, "name": name, "device": device["public"], "device_name": "demo",
                "signature": signed["signature"], "list": made["mine"]["list"], "sealed": made["recovery"]["sealed"],
            }))
            .await?;
            println!("{}", json!({ "token": session["token"], "id": session["user"]["id"], "code": made["recovery"]["code"] }));
        }
        _ => eprintln!("see the top of examples/demo.rs"),
    }
    Ok(())
}
