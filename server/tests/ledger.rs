//! That nobody is ever shown a list which is not in the public record, and that the record holds.
mod common;
use common::*;
use keys::{
    ledger::{Answer, Head, Question},
    Bot, DeviceList,
};
use serde_json::{json, Value};

async fn ask(s: &Server, who: &str, q: &Question) -> Answer {
    let (code, v) = s.post(who, "/v1/ledger", serde_json::to_value(q).unwrap()).await;
    assert_eq!(code, 200, "{v}");
    let a: Answer = serde_json::from_value(v).unwrap();
    assert!(a.head.is_signed() && a.at().is_some());
    a
}

fn about(people: &[(&str, u64)], from: u64, own: bool) -> Question {
    Question { from, own, heard: vec![], people: people.iter().map(|(p, n)| (p.to_string(), *n)).collect(), ..Question::default() }
}

fn list(v: &Value) -> DeviceList {
    serde_json::from_str(v.as_str().unwrap()).unwrap()
}

fn goes_on(old: &Head, new: &Answer) -> bool {
    old.leads_to(&new.head, &new.ways[&old.n])
}

#[tokio::test]
async fn every_way_to_a_list_goes_through_the_record() {
    let s = Server::start(None).await;
    let (a, b) = (s.join("aoi").await, s.join("haru").await);
    let none = ask(&s, &b.token, &Question { names: [("aoi".into(), 0)].into(), ..about(&[(&a.id, 0)], 0, false) }).await;
    assert!(none.people.is_empty() && none.names.is_empty(), "they have nothing to do with each other");
    s.befriend(&a, &b, "haru").await;
    let first = ask(&s, &b.token, &about(&[(&a.id, 0)], 0, true)).await;
    assert_eq!(first.head.n, 2);
    first.check_friend(&list(&a.mine["list"]), 0, 0).unwrap();
    assert_eq!(first.check_own(&list(&b.mine["list"])), Ok(vec![]));

    // A further device, a bot, and an account that has ended.
    let phone = s.new_device(&a).await;
    let more = keys_ask(json!({ "op": "change", "pin": a.mine["pin"], "list": a.mine["list"], "account": a.id, "device": a.secret, "add": [phone.key], "remove": [] }));
    assert!(more["list"].is_string(), "{more}");
    let (code, v) = s.call(&a.token, reqwest::Method::PUT, "/v1/keys/list", json!({ "list": more["list"] })).await;
    assert_eq!(code, 200, "{v}");
    let (bot, _) = Bot::generate().unwrap();
    assert_eq!(s.post(&a.token, "/v1/bots", register(&a, &bot, "天気")).await.0, 200);
    let now = ask(&s, &b.token, &about(&[(&a.id, 2)], 2, true)).await;
    let hers = ask(&s, &a.token, &about(&[(&bot.list.account, 0)], 2, true)).await;
    assert!(goes_on(&first.head, &now) && now.head.n == 4);
    now.check_friend(&list(&more["list"]), 2, 1).unwrap();
    hers.check_friend(&bot.list, 0, 0).unwrap();
    assert!(ask(&s, &b.token, &about(&[(&bot.list.account, 0)], 0, false)).await.people.is_empty());
    assert_eq!(now.check_own(&list(&b.mine["list"])), Ok(vec![]));
    assert!(now.check_friend(&list(&a.mine["list"]), 2, 1).is_err(), "the shorter one is out of date");

    // Someone nobody knows is left out, and states that never were have no proof.
    let odd = Question { heard: vec![99], from: 0, ..about(&[("nobody", 0)], 0, false) };
    let odd = ask(&s, &b.token, &odd).await;
    assert!(odd.people.is_empty() && odd.ways.is_empty());
    assert_eq!(s.post("", "/v1/ledger", serde_json::to_value(about(&[], 0, false)).unwrap()).await.0, 401);
    assert_eq!(s.post(&phone.token, "/v1/ledger", serde_json::to_value(about(&[], 0, false)).unwrap()).await.0, 200);
    let many: Vec<String> = (0..201).map(|i| i.to_string()).collect();
    assert_eq!(s.post(&b.token, "/v1/ledger", serde_json::to_value(about(&many.iter().map(|m| (&**m, 0)).collect::<Vec<_>>(), 0, false)).unwrap()).await.0, 400);
}

#[tokio::test]
async fn it_holds_while_many_write_at_once() {
    let s = Server::start(None).await;
    let a = s.join("aoi").await;
    let start = ask(&s, &a.token, &about(&[], 0, true)).await.head;
    let bots: Vec<_> = (0..24).map(|_| Bot::generate().unwrap().0).collect();
    let writes = futures_util::future::join_all(bots.iter().map(|b| s.post(&a.token, "/v1/bots", register(&a, b, "x"))));
    let reads = async {
        let mut old = start.clone();
        for _ in 0..12 {
            let new = ask(&s, &a.token, &about(&[], old.n, true)).await;
            assert!(goes_on(&old, &new));
            assert_eq!(new.check_own(&list(&a.mine["list"])), Ok(vec![]));
            old = new.head;
        }
    };
    let (done, ()) = tokio::join!(writes, reads);
    let made = done.iter().filter(|(code, _)| *code == 200).count() as u64;
    assert_eq!(made, 24, "{done:?}");
    let all = ask(&s, &a.token, &about(&[], start.n, false)).await;
    assert_eq!(all.head.n, start.n + made, "one state for each, and none for what was refused");
    assert!(goes_on(&start, &all));
}

#[tokio::test]
async fn accounts_from_before_are_entered_and_time_goes_on() {
    let s = Server::start(None).await;
    let (a, b) = (s.join("aoi").await, s.join("haru").await);
    s.befriend(&a, &b, "haru").await;
    let old = ask(&s, &a.token, &about(&[], 0, true)).await;
    // As if this server had been started without a record so far.
    for t in ["ledger_states", "ledger_parts", "ledger_nodes"] {
        chat_server::db::query(&format!("DELETE FROM {t}")).execute(&s.state.db).await.unwrap();
    }
    chat_server::enter_all(&s.state).await.unwrap();
    chat_server::enter_all(&s.state).await.unwrap();
    let now = ask(&s, &a.token, &about(&[(&b.id, 0)], 0, true)).await;
    assert_eq!((now.head.n, &now.head.key), (2, &old.head.key));
    now.check_friend(&list(&b.mine["list"]), 0, 0).unwrap();
    assert_eq!(now.check_own(&list(&a.mine["list"])), Ok(vec![]));
    // Nothing happens for a while. Whoever asks then is told that it is still so.
    let before = ask(&s, &a.token, &about(&[], 0, false)).await;
    assert_eq!(before.head.n, 2);
    chat_server::beat_after(&s.state, 0).await.unwrap();
    let after = ask(&s, &a.token, &about(&[(&b.id, 2)], 2, true)).await;
    assert!(after.head.n == 3 && goes_on(&before.head, &after));
    after.check_friend(&list(&b.mine["list"]), 2, 1).unwrap();
    assert_eq!(after.check_own(&list(&a.mine["list"])), Ok(vec![]));
}

#[tokio::test]
async fn an_id_stands_in_the_record_with_its_account() {
    let s = Server::start(None).await;
    let (a, b) = (s.join("aoi").await, s.join("haru").await);
    s.befriend(&a, &b, "haru").await;
    let q = Question { names: [("aoi".into(), 0)].into(), own_name: Some("haru".into()), ..about(&[], 0, true) };
    let now = ask(&s, &b.token, &q).await;
    assert_eq!(now.head.n, 2, "an ID goes in together with the list");
    assert_eq!(now.check_name("aoi", &a.id, 0, 0), Ok(1));
    assert!(now.check_name("aoi", &b.id, 0, 0).is_err());
    assert_eq!(now.check_own_name("haru", &b.id, 0), Ok((1, vec![])));
    // What an older server has missed is made up for, and nothing is entered twice.
    chat_server::db::query("UPDATE users SET handle = 'aoi2' WHERE id = ?").bind(&a.id).execute(&s.state.db).await.unwrap();
    chat_server::enter_all(&s.state).await.unwrap();
    chat_server::enter_all(&s.state).await.unwrap();
    let now = ask(&s, &b.token, &Question { names: [("aoi2".into(), 0)].into(), ..about(&[], 2, true) }).await;
    assert_eq!((now.head.n, now.check_name("aoi2", &a.id, 0, 0)), (3, Ok(1)));
}
