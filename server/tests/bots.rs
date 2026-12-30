mod common;
use chat_server::close_now;
use common::*;
use futures_util::StreamExt;
use keys::{Bot, DeviceList, Key, bot_account, hex};
use reqwest::Method;
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

async fn status(s: &Server, token: &str) -> u16 {
    s.call(token, Method::GET, "/v1/home", Value::Null).await.0
}

#[tokio::test]
async fn only_a_proper_bot_is_let_in_and_only_once() {
    let s = Server::start(None).await;
    let (a, b) = (s.join("aoi").await, s.join("haru").await);
    let (bot, _) = Bot::generate().unwrap();
    let input = register(&a, &bot, "天気");
    let list: DeviceList = serde_json::from_str(input["list"].as_str().unwrap()).unwrap();
    let with = |list: &DeviceList| plus(input.clone(), json!({ "list": serde_json::to_string(list).unwrap() }));
    // Two devices, no device, somebody's number or a number written in another way.
    let (person, one, two) = (Key::generate().unwrap(), Key::generate().unwrap(), Key::generate().unwrap());
    let own = |account: &str| DeviceList::new(account, person.public());
    let id = bot_account(person.public()).unwrap();
    let alone = |account: &str| own(account).with(&person.pair, one.public(), false).unwrap();
    for bad in [alone(&id).with(&person.pair, two.public(), false).unwrap(), own(&id), alone(&id.to_uppercase()), alone(&id.replace('-', "")), alone("bot"), alone(&b.id), alone(&uuid::Uuid::new_v4().to_string()), alone(&bot.list.account)] {
        assert_eq!(s.post(&a.token, "/v1/bots", with(&bad)).await.0, 400);
    }
    let taken = own(&id).with(&person.pair, &hex::decode(b.key.as_str().unwrap()).unwrap(), false).unwrap();
    assert_eq!(s.post(&a.token, "/v1/bots", with(&taken)).await.0, 400, "somebody's device");
    let mut forged = list.clone();
    forged.account = id.clone();
    assert_eq!(s.post(&a.token, "/v1/bots", with(&forged)).await.0, 400);
    for _ in 0..2 {
        assert_eq!(s.post(&a.token, "/v1/bots", input.clone()).await, (200, json!({ "id": bot.list.account })), "the answer may get lost");
    }
    assert_eq!(s.post(&b.token, "/v1/bots", register(&b, &bot, "x")).await.0, 409, "it has an owner");
    let home = s.get(&a.token, "/v1/home").await;
    assert_eq!(home["friends"].as_array().unwrap().len(), 1);
    assert_eq!(home["lists"][&bot.list.account], input["list"]);
}

#[tokio::test]
async fn a_bot_signs_in_with_its_own_key_and_learns_its_owner() {
    let s = Server::start(None).await;
    let a = s.join("aoi").await;
    let (bot, key) = Bot::generate().unwrap();
    assert_eq!(bot_in(&s, &key).await.0, 404, "nobody has added it yet");
    assert_eq!(s.post(&a.token, "/v1/bots", register(&a, &bot, "天気")).await.0, 200);
    let (code, first) = bot_in(&s, &key).await;
    assert_eq!(code, 200, "{first}");
    let owner = bot.meet(&hex::decode(first["greeting"].as_str().unwrap()).unwrap()).unwrap();
    assert_eq!((owner.account, hex::encode(&owner.person)), (a.id.clone(), text(&a.mine["pin"]["person"])));
    let first = text(&first["session"]["token"]);
    assert_eq!(status(&s, &first).await, 200);
    let second = text(&bot_in(&s, &key).await.1["session"]["token"]);
    assert_eq!((status(&s, &first).await, status(&s, &second).await), (401, 200), "one at a time");
    // A number is good once and only for the key that signed it.
    let nonce = s.post("", "/v1/bots/nonce", json!({})).await.1["nonce"].clone();
    let sign = |key: &Key, nonce: &Value| hex::encode(&key.sign_in(&format!("bot:{}", nonce.as_str().unwrap())).unwrap());
    let ask = |signature: String, nonce: &Value| json!({ "device": hex::encode(key.public()), "nonce": nonce, "signature": signature });
    assert_eq!(s.post("", "/v1/bots/signin", ask(sign(&Key::generate().unwrap(), &nonce), &nonce)).await.0, 401);
    assert_eq!(s.post("", "/v1/bots/signin", ask(sign(&key, &nonce), &nonce)).await.0, 200);
    assert_eq!(s.post("", "/v1/bots/signin", ask(sign(&key, &nonce), &nonce)).await.0, 401);
    let own = json!("made up");
    assert_eq!(s.post("", "/v1/bots/signin", ask(sign(&key, &own), &own)).await.0, 401);
    // Nor does a person's phone get in this way.
    let phone = Key::from_bytes(&hex::decode(a.secret.as_str().unwrap()).unwrap()).unwrap();
    assert_eq!(bot_in(&s, &phone).await.0, 404);
}

#[tokio::test]
async fn a_bot_can_only_talk_with_its_owner() {
    let s = Server::start(None).await;
    let (a, b) = (s.join("aoi").await, s.join("haru").await);
    s.befriend(&a, &b, "haru").await;
    // Its operator kept the key that signs for it, and changed the program.
    let (person, one, two) = (Key::generate().unwrap(), Key::generate().unwrap(), Key::generate().unwrap());
    let id = bot_account(person.public()).unwrap();
    let list = DeviceList::new(&id, person.public()).with(&person.pair, one.public(), false).unwrap();
    let new = json!({ "name": "天気", "greeting": "00", "list": serde_json::to_string(&list).unwrap() });
    assert_eq!(s.post(&a.token, "/v1/bots", new.clone()).await.0, 200);
    let bot = text(&bot_in(&s, &one).await.1["session"]["token"]);
    let longer = serde_json::to_string(&list.with(&person.pair, two.public(), false).unwrap()).unwrap();
    let no = Value::Null;
    for (method, path, body) in [
        (Method::PUT, "/v1/keys/list".to_owned(), json!({ "list": longer })),
        (Method::POST, "/v1/logins".into(), json!({ "ticket": "x", "signature": "" })),
        (Method::DELETE, "/v1/me".into(), no.clone()),
        (Method::POST, "/v1/me/stay".into(), no.clone()),
        (Method::POST, "/v1/restart".into(), json!({ "list": longer, "sealed": "", "box": "" })),
        (Method::DELETE, "/v1/restart".into(), no.clone()),
        (Method::POST, "/v1/bots".into(), new),
        (Method::POST, "/v1/friends".into(), json!({ "handle": "haru" })),
        (Method::GET, "/v1/users/haru".into(), no.clone()),
        (Method::GET, "/v1/invite".into(), no.clone()),
        (Method::GET, "/v1/history?to=x".into(), no.clone()),
        (Method::POST, "/v1/assist".into(), json!({ "what": "summary", "chat": [{ "me": true, "text": "x" }] })),
        (Method::POST, format!("/v1/mls/rooms/{}", "a".repeat(32)), no.clone()),
        (Method::POST, format!("/v1/mls/devices/{}/package", b.key.as_str().unwrap()), no.clone()),
        (Method::GET, format!("/v1/mls/people/{}/list", b.id), no.clone()),
    ] {
        let (code, body) = s.call(&bot, method, &path, body).await;
        assert!([403, 404].contains(&code), "{path}: {code} {body}");
    }
    assert_eq!(status(&s, &bot).await, 200);
    // Nor can anybody bring it together with others.
    let handle = text(&s.get(&a.token, "/v1/home").await["friends"].as_array().unwrap().iter().find(|f| f["kind"] == "bot").unwrap()["handle"]);
    for who in [&a, &b] {
        assert_eq!(s.post(&who.token, "/v1/friends", json!({ "handle": handle })).await.0, 404);
    }
    let group = "b".repeat(32);
    assert_eq!(s.post(&a.token, &format!("/v1/mls/rooms/{group}"), no.clone()).await.0, 200);
    let change = json!({ "id": "1", "bytes": envelope(&group, 0, 3, "x"), "people": [a.id, id] });
    assert_eq!(s.post(&a.token, &format!("/v1/mls/rooms/{group}/envelopes"), change).await.0, 403);
    assert_eq!(s.call(&b.token, Method::GET, &format!("/v1/mls/people/{id}/list"), no.clone()).await.0, 404);
    assert_eq!(s.call(&b.token, Method::DELETE, &format!("/v1/friends/{id}"), no).await.0, 200);
    assert_eq!(status(&s, &bot).await, 200, "only its owner can delete it");
}

#[tokio::test]
async fn a_bot_ends_with_its_owners_account_or_when_deleted() {
    let s = Server::start(None).await;
    for way in ["friend", "account"] {
        let a = s.join(way).await;
        let (bot, key) = Bot::generate().unwrap();
        assert_eq!(s.post(&a.token, "/v1/bots", register(&a, &bot, "目印の名前")).await.0, 200);
        let token = text(&bot_in(&s, &key).await.1["session"]["token"]);
        assert_eq!(s.post(&token, "/v1/mls/packages", json!({ "bytes": "AAAA", "expires": chat_server::now_ms() / 1000 + 9999 })).await.0, 200);
        let mut request = format!("ws://{}/v1/ws", s.base).into_client_request().unwrap();
        request.headers_mut().insert("authorization", format!("Bearer {token}").parse().unwrap());
        let mut live = tokio_tungstenite::connect_async(request).await.unwrap().0;
        assert!(live.next().await.unwrap().is_ok());
        // Another phone, or a new code, changes nothing for the bot.
        let new = keys_ask(json!({ "op": "new_code", "account": a.id, "list": a.mine["list"], "code": a.recovery["code"], "sealed": a.recovery["sealed"], "device": a.secret, "n": 1 }));
        assert_eq!(s.call(&a.token, Method::PUT, "/v1/keys/sealed", new).await.0, 200);
        assert_eq!(status(&s, &token).await, 200);
        if way == "friend" {
            assert_eq!(s.call(&a.token, Method::DELETE, &format!("/v1/friends/{}", bot.list.account), Value::Null).await.0, 200);
        } else {
            assert_eq!(s.call(&a.token, Method::DELETE, "/v1/me", Value::Null).await.0, 200);
            chat_server::db::query("UPDATE users SET leaves_at = 1 WHERE id = ?").bind(&a.id).execute(&s.state.db).await.unwrap();
            close_now(&s.state).await.unwrap();
        }
        assert_eq!((status(&s, &token).await, bot_in(&s, &key).await.0), (401, 404), "{way}");
        let ended = tokio::time::timeout(std::time::Duration::from_secs(5), async { while let Some(Ok(m)) = live.next().await { if m.is_close() { break } } }).await;
        assert!(ended.is_ok(), "hung up on");
        for (table, column) in [("devices", "user_id"), ("bots", "user_id"), ("sessions", "user_id"), ("friends", "friend_id")] {
            let left: i64 = chat_server::db::query_scalar(&format!("SELECT COUNT(*) FROM {table} WHERE {column} = ?")).bind(&bot.list.account).fetch_one(&s.state.db).await.unwrap();
            assert_eq!(left, 0, "{table}");
        }
        let packages: i64 = chat_server::db::query_scalar("SELECT COUNT(*) FROM packages WHERE device = ?").bind(hex::encode(key.public())).fetch_one(&s.state.db).await.unwrap();
        assert_eq!(packages, 0);
        let name: String = chat_server::db::query_scalar("SELECT name FROM users WHERE id = ?").bind(&bot.list.account).fetch_one(&s.state.db).await.unwrap();
        assert_eq!(name == "目印の名前", way == "friend", "the old chat keeps its name, a deleted account nothing");
        if way == "friend" {
            assert_eq!(s.post(&a.token, "/v1/bots", register(&a, &bot, "x")).await.0, 409, "a deleted bot does not come back");
        }
    }
}
