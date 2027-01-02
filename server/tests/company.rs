//! Operators coming in with their account at the company, and hearing of reports. Tachyon is played
//! by a server of our own.
mod common;

use std::{collections::HashMap, future::IntoFuture, sync::{Arc, Mutex}, time::Duration};

use axum::{extract::State as Ctx, http::{HeaderMap, StatusCode}, response::{IntoResponse, Response}, routing::{get, post}, Form, Json, Router};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use chat_server::{operators, Company, Way};
use common::*;
use reqwest::{redirect::Policy, Client, Method, Url};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

/// By code: whose it is, and the challenge it was asked for with. And the sessions that were ended.
#[derive(Default)]
struct Inner {
    codes: Mutex<HashMap<String, (String, String)>>,
    ended: Mutex<Vec<String>>,
}
type Tachyon = Arc<Inner>;

async fn token(Ctx(t): Ctx<Tachyon>, Form(form): Form<HashMap<String, String>>) -> Response {
    let kept = t.codes.lock().unwrap().remove(&form["code"]);
    let proved = URL_SAFE_NO_PAD.encode(Sha256::digest(&form["code_verifier"]));
    match kept.filter(|k| k.1 == proved && form["client_secret"] == "secret" && form["redirect_uri"].ends_with("/callback")) {
        Some((who, _)) => Json(json!({ "access_token": who, "refresh_token": "refresh" })).into_response(),
        None => StatusCode::BAD_REQUEST.into_response(),
    }
}

async fn userinfo(headers: HeaderMap) -> Json<Value> {
    Json(json!({ "sub": headers["authorization"].to_str().unwrap().strip_prefix("Bearer ").unwrap() }))
}

async fn revoke(Ctx(t): Ctx<Tachyon>, Json(body): Json<Value>) {
    t.ended.lock().unwrap().push(text(&body["token"]));
}

struct Browser {
    desk: String,
    http: Client,
    tachyon: Tachyon,
    cookies: HashMap<String, String>,
}

impl Browser {
    async fn get(&mut self, path: &str) -> (u16, HeaderMap, String) {
        let cookies: Vec<String> = self.cookies.iter().map(|(n, v)| format!("{n}={v}")).collect();
        let reply = self.http.get(format!("{}{path}", self.desk)).header("cookie", cookies.join("; ")).send().await.unwrap();
        for cookie in reply.headers().get_all("set-cookie") {
            let cookie = cookie.to_str().unwrap();
            assert!(cookie.contains("HttpOnly"), "{cookie}");
            let (name, value) = cookie.split(';').next().unwrap().split_once('=').unwrap();
            assert!(cookie.contains(if name == "operator" { "SameSite=Strict" } else { "SameSite=Lax" }), "{cookie}");
            self.cookies.insert(name.into(), value.into());
        }
        (reply.status().as_u16(), reply.headers().clone(), reply.text().await.unwrap())
    }
    /// Goes to Tachyon's page and signs in there. Gives the way back.
    async fn sign_in(&mut self, who: &str) -> String {
        let (status, headers, _) = self.get("/signin").await;
        assert_eq!(status, 303);
        let asked: HashMap<String, String> = Url::parse(headers["location"].to_str().unwrap()).unwrap().query_pairs().into_owned().collect();
        assert_eq!((&*asked["scope"], &*asked["client_id"], &*asked["redirect_uri"]), ("openid", "client", &*format!("{}/callback", self.desk)));
        self.tachyon.codes.lock().unwrap().insert("code".into(), (who.into(), asked["code_challenge"].clone()));
        format!("/callback?code=code&state={}", asked["state"])
    }
    async fn save(&mut self, handle: &str) -> u16 {
        let page = self.get("/").await.2;
        let mark = page.split("name=\"mark\" value=\"").nth(1).unwrap().split('"').next().unwrap().to_owned();
        let cookie = format!("operator={}", self.cookies["operator"]);
        self.http.post(format!("{}/notice", self.desk)).header("cookie", cookie).form(&[("mark", &*mark), ("handle", handle)]).send().await.unwrap().status().as_u16()
    }
}

async fn start() -> (Server, Browser) {
    let (tachyon, listener) = (Tachyon::default(), tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap());
    let issuer = format!("http://{}", listener.local_addr().unwrap());
    let pages = Router::new().route("/oauth2/token", post(token)).route("/oauth2/userinfo", get(userinfo)).route("/oauth2/revoke", post(revoke)).with_state(tachyon.clone());
    tokio::spawn(axum::serve(listener, pages).into_future());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let desk = format!("http://{}", listener.local_addr().unwrap());
    let s = Server::company(Company::new(&desk, &issuer, "client".into(), "secret".into(), " 佐藤 = us_sato, broken, =us_nobody")).await;
    tokio::spawn(axum::serve(listener, operators::app(s.state.clone())).into_future());
    (s, Browser { desk, http: Client::builder().redirect(Policy::none()).build().unwrap(), tachyon, cookies: HashMap::new() })
}

async fn report(s: &Server, by: &Person, about: &Person) {
    assert_eq!(s.post(&by.token, "/v1/reports", json!({ "user_id": about.id, "reason": "abuse", "messages": [] })).await.0, 200);
}

/// What the phones were sent since the last call.
async fn sent(s: &Server) -> Vec<(String, Value)> {
    tokio::time::sleep(Duration::from_millis(250)).await;
    let Way::Memory(all) = &s.state.push.way else { panic!() };
    std::mem::take(&mut *all.lock().unwrap()).into_iter().map(|one| (one.token, one.payload["warning"].clone())).collect()
}

#[tokio::test]
async fn only_those_on_the_list_come_in() {
    let (_s, mut b) = start().await;
    assert_eq!(b.get("/").await.0, 303);
    let page = b.get("/login").await.2;
    assert!(page.contains("/signin") && !page.contains("type=\"password\""));

    let back = b.sign_in("us_sato").await;
    let (status, _, page) = b.get(&back).await;
    assert!(status == 200 && page.contains("url=/"), "{page}");
    assert!(b.get("/").await.2.contains("佐藤"));
    assert_eq!(*b.tachyon.ended.lock().unwrap(), ["refresh"]);

    for stranger in ["us_other", "<b>", "us_nobody"] {
        b.cookies.clear();
        let back = b.sign_in(stranger).await;
        let (status, _, page) = b.get(&back).await;
        assert!(status == 403 && !page.contains("<b>"), "{page}");
        assert!(!b.cookies.contains_key("operator"));
        assert_eq!(b.get("/").await.0, 303);
    }
}

#[tokio::test]
async fn a_sign_in_ends_where_it_began_and_only_once() {
    let (_s, mut b) = start().await;
    let back = b.sign_in("us_sato").await;
    // Someone else's browser, which was sent this link.
    let turn = std::mem::take(&mut b.cookies);
    assert_eq!(b.get(&back).await.0, 403);
    b.cookies = turn;
    assert_eq!(b.get("/callback").await.0, 403);
    assert_eq!(b.get(&back.replace("code=code&", "")).await.0, 403, "they gave up");
    assert_eq!(b.get(&back).await.0, 403, "used up by that");
    let back = b.sign_in("us_sato").await;
    assert_eq!(b.get(&back).await.0, 200);
    assert_eq!(b.get(&back).await.0, 403);
}

#[tokio::test]
async fn keys_and_old_names_are_worth_nothing_here() {
    let (s, mut b) = start().await;
    let key = operators::add(&s.state, "鈴木").await.unwrap().unwrap();
    let tried = b.http.post(format!("{}/login", b.desk)).form(&[("key", &key)]).send().await.unwrap();
    assert_eq!(tried.status(), 403);
    let back = b.sign_in("us_sato").await;
    b.get(&back).await;
    // As if the list had changed since.
    chat_server::db::query("UPDATE operator_sessions SET operator = '田中'").execute(&s.state.db).await.unwrap();
    assert_eq!(b.get("/").await.0, 303);
}

#[tokio::test]
async fn a_report_rings_the_phone_of_whoever_asked_for_it() {
    let (s, mut b) = start().await;
    let (a, c, me) = (s.join("aoi").await, s.join("haru").await, s.join("sato").await);
    let key = "07".repeat(32);
    for (who, phone) in [(&a, "aaaaaaaa01"), (&me, "cccccccc01")] {
        assert_eq!(s.call(&who.token, Method::PUT, "/v1/push", json!({ "token": phone, "key": key })).await.0, 200);
    }
    let back = b.sign_in("us_sato").await;
    b.get(&back).await;
    assert!(b.get("/").await.2.contains("いまは知らせません"));
    report(&s, &a, &c).await;
    assert_eq!(sent(&s).await, []);

    assert_eq!(b.save("nobody").await, 404);
    assert_eq!(b.save(" @Sato ").await, 303);
    assert!(b.get("/").await.2.contains("@sato のスマホ"));
    report(&s, &a, &c).await;
    assert_eq!(sent(&s).await, [("cccccccc01".to_owned(), json!("report"))]);

    // Whoever may not come in any more hears nothing either.
    chat_server::db::query("UPDATE operator_notices SET operator = '田中'").execute(&s.state.db).await.unwrap();
    report(&s, &a, &c).await;
    assert_eq!(sent(&s).await, []);
    assert_eq!(b.save("sato").await, 303);
    assert_eq!(b.save("").await, 303);
    report(&s, &a, &c).await;
    assert_eq!(sent(&s).await, []);
}
