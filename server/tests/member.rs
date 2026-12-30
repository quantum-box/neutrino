//! Signing in on Tachyon's pages, and leaving there. Tachyon is played by a server of our own.
mod common;

use std::{collections::HashMap, future::IntoFuture, sync::{Arc, Mutex}};

use axum::{extract::State as Ctx, http::{HeaderMap, StatusCode}, response::{IntoResponse, Response}, routing::{get, post}, Form, Json, Router};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use chat_server::{db, now_ms, Files, Member, Push, Sms, State, Way};
use common::*;
use jsonwebtoken::{jwk::{Jwk, JwkSet}, Algorithm, EncodingKey, Header};
use reqwest::{Method, Url};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const CLIENT: &str = "client-1";
const SECRET: &str = "a secret of the server";
const CALLBACK: &str = "https://chat.example/callback";

/// What the pretended Tachyon says and what it was asked.
struct Inner {
    issuer: String,
    /// By code: whose it is, and the challenge it was asked for with.
    codes: Mutex<HashMap<String, (String, String)>>,
    /// Changes the next token: claims to replace, and the type in its header.
    odd: Mutex<(Value, &'static str)>,
    left: Mutex<Vec<String>>,
    broken: Mutex<bool>,
    revoked: Mutex<Vec<String>>,
    asked: Mutex<Vec<String>>,
}
type Tachyon = Arc<Inner>;

fn signing_key() -> EncodingKey {
    EncodingKey::from_rsa_pem(include_bytes!("common/test-only-key.pem")).unwrap()
}

fn is_the_server(form: &HashMap<String, String>) -> bool {
    form["client_id"] == CLIENT && form["client_secret"] == SECRET
}

async fn token(Ctx(t): Ctx<Tachyon>, Form(form): Form<HashMap<String, String>>) -> Response {
    let kept = t.codes.lock().unwrap().remove(&form["code"]);
    let proved = URL_SAFE_NO_PAD.encode(Sha256::digest(&form["code_verifier"]));
    let Some((who, _)) = kept.filter(|k| k.1 == proved && is_the_server(&form) && form["redirect_uri"] == CALLBACK && form["grant_type"] == "authorization_code") else {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "invalid_grant" }))).into_response();
    };
    let (changes, typ) = std::mem::replace(&mut *t.odd.lock().unwrap(), (json!({}), "at+jwt"));
    let claims = json!({ "iss": t.issuer, "aud": CLIENT, "client_id": CLIENT, "sub": who, "exp": now_ms() / 1000 + 600 });
    let header = Header { kid: Some("k1".into()), typ: Some(typ.into()), ..Header::new(Algorithm::RS256) };
    let access = jsonwebtoken::encode(&header, &plus(claims, changes), &signing_key()).unwrap();
    Json(json!({ "access_token": access, "refresh_token": format!("refresh-{who}"), "token_type": "Bearer" })).into_response()
}

async fn revoke(Ctx(t): Ctx<Tachyon>, Form(form): Form<HashMap<String, String>>) {
    assert!(is_the_server(&form));
    t.revoked.lock().unwrap().push(form["token"].clone());
}

async fn status(Ctx(t): Ctx<Tachyon>, Form(form): Form<HashMap<String, String>>) -> Response {
    assert!(is_the_server(&form));
    t.asked.lock().unwrap().push(form["members"].clone());
    if *t.broken.lock().unwrap() {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let left = t.left.lock().unwrap();
    let (withdrawn, others): (Vec<&str>, Vec<&str>) = form["members"].split(' ').partition(|m| left.iter().any(|l| l == m));
    let (unknown, active): (Vec<&str>, Vec<&str>) = others.into_iter().partition(|m| m.contains("unknown"));
    Json(json!({ "active": active, "withdrawn": withdrawn, "unknown": unknown })).into_response()
}

async fn jwks() -> Json<JwkSet> {
    let mut public = Jwk::from_encoding_key(&signing_key(), Algorithm::RS256).unwrap();
    public.common.key_id = Some("k1".into());
    Json(JwkSet { keys: vec![public] })
}

async fn start() -> (Server, Tachyon) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let issuer = format!("http://{}/end-users/eud_1", listener.local_addr().unwrap());
    let t: Tachyon = Arc::new(Inner {
        issuer: issuer.clone(),
        codes: Mutex::default(),
        odd: Mutex::new((json!({}), "at+jwt")),
        left: Mutex::default(),
        broken: Mutex::default(),
        revoked: Mutex::default(),
        asked: Mutex::default(),
    });
    let pages = Router::new()
        .route("/oauth2/token", post(token))
        .route("/oauth2/revoke", post(revoke))
        .route("/oauth2/jwks", get(jwks))
        .route("/members/status", post(status))
        .with_state(t.clone());
    tokio::spawn(axum::serve(listener, Router::new().nest("/end-users/eud_1", pages)).into_future());
    let member = Member::new(&issuer, CLIENT.into(), SECRET.into(), "https://chat.example/");
    (Server::member(Some(member)).await, t)
}

/// A sign-in that is under way: what the app keeps, and what the browser was sent to Tachyon with.
struct Begun {
    verifier: String,
    page: HashMap<String, String>,
}

async fn begin(s: &Server, t: &Tachyon) -> Begun {
    let verifier = keys::hex::encode(&Sha256::digest(now_ms().to_string()));
    let challenge = keys::hex::encode(&Sha256::digest(&verifier));
    let (status, begun) = s.post("", "/v1/member/start", json!({ "challenge": challenge })).await;
    assert_eq!(status, 200, "{begun}");
    let url = Url::parse(begun["url"].as_str().unwrap()).unwrap();
    assert!(url.as_str().starts_with(&format!("{}/oauth2/authorize?", t.issuer)));
    Begun { verifier, page: url.query_pairs().into_owned().collect() }
}

/// The person signs in as `who`. Returns what the browser is sent back with.
fn agree(t: &Tachyon, begun: &Begun, who: &str) -> Vec<(&'static str, String)> {
    assert_eq!((&*begun.page["client_id"], &*begun.page["redirect_uri"], &*begun.page["scope"]), (CLIENT, CALLBACK, "openid"));
    assert_eq!((&*begun.page["response_type"], &*begun.page["code_challenge_method"]), ("code", "S256"));
    let code = format!("code-{who}-{}", &begun.page["state"][..8]);
    t.codes.lock().unwrap().insert(code.clone(), (who.into(), begun.page["code_challenge"].clone()));
    vec![("state", begun.page["state"].clone()), ("iss", t.issuer.clone()), ("code", code)]
}

/// Where the browser goes on to from the callback: the query of the link into the app.
async fn back(s: &Server, answer: &[(&str, String)]) -> String {
    let http = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap();
    let url = Url::parse_with_params(&format!("http://{}/callback", s.base), answer).unwrap();
    let reply = http.get(url).send().await.unwrap();
    assert_eq!(reply.status(), 303);
    let head = |headers: &HeaderMap, name: &str| headers[name].to_str().unwrap().to_owned();
    assert_eq!(head(reply.headers(), "cache-control"), "no-store");
    head(reply.headers(), "location").strip_prefix("musubi://member?").unwrap().to_owned()
}

async fn finish(s: &Server, went: &str, verifier: &str) -> (u16, Value) {
    let code = went.strip_prefix("code=").unwrap_or_else(|| panic!("{went}"));
    s.post("", "/v1/member/finish", json!({ "code": code, "verifier": verifier })).await
}

async fn ticket(s: &Server, t: &Tachyon, who: &str) -> Value {
    let begun = begin(s, t).await;
    let (status, ticket) = finish(s, &back(s, &agree(t, &begun, who)).await, &begun.verifier).await;
    assert_eq!(status, 200, "{ticket}");
    ticket
}

async fn join(s: &Server, t: &Tachyon, who: &str, handle: &str) -> Person {
    let (status, body, person) = s.sign_up(handle, handle, "", &ticket(s, t, who).await).await;
    assert_eq!(status, 200, "{body}");
    person
}

async fn is_in(s: &Server, who: &Person) -> bool {
    s.call(&who.token, Method::GET, "/v1/home", Value::Null).await.0 == 200
}

#[tokio::test]
async fn members_lead_to_people() {
    let (s, t) = start().await;
    assert_eq!(s.get("", "/v1/methods").await["tachyon"], json!(true));
    let a = join(&s, &t, "eu_a", "aoi").await;
    assert_eq!(*t.revoked.lock().unwrap(), ["refresh-eu_a"], "nothing stays open there");
    assert_eq!(s.get(&a.token, "/v1/keys").await["tachyon"], json!(true));
    let again = ticket(&s, &t, "eu_a").await;
    assert_eq!((&again["user"]["id"], &again["account"]), (&json!(a.id), &json!(a.id)));
    assert_eq!(ticket(&s, &t, "eu_b").await["user"], Value::Null);
    let subjects: Vec<String> = db::query_scalar("SELECT subject FROM logins WHERE kind = 'tachyon'").fetch_all(&s.state.db).await.unwrap();
    assert_eq!(subjects, ["eud_1/eu_a"], "a member is only somebody within their directory");
}

#[tokio::test]
async fn only_the_app_that_began_can_finish_and_only_once() {
    let (s, t) = start().await;
    let begun = begin(&s, &t).await;
    let answer = agree(&t, &begun, "eu_a");
    let went = back(&s, &answer).await;
    assert_eq!(back(&s, &answer).await, "error=failed", "the same answer again");
    assert_eq!(finish(&s, &went, "not the secret").await.0, 410);
    assert_eq!(finish(&s, &went, &begun.verifier).await.0, 410, "one try");

    let begun = begin(&s, &t).await;
    let went = back(&s, &agree(&t, &begun, "eu_a")).await;
    assert_eq!(finish(&s, &went, &begun.verifier).await.0, 200);
    assert_eq!(finish(&s, &went, &begun.verifier).await.0, 410, "twice");

    let begun = begin(&s, &t).await;
    let went = back(&s, &agree(&t, &begun, "eu_a")).await;
    db::query("UPDATE member_answers SET expires_at = 1").execute(&s.state.db).await.unwrap();
    assert_eq!(finish(&s, &went, &begun.verifier).await.0, 410, "too late");
    for wrong in ["", "ab", "not hex"] {
        assert_eq!(s.post("", "/v1/member/start", json!({ "challenge": wrong })).await.0, 400);
    }
}

#[tokio::test]
async fn answers_and_tokens_for_others_are_refused() {
    let (s, t) = start().await;
    // They gave up, or somebody made the answer up.
    for change in [("code", None), ("iss", None), ("iss", Some("https://another.example")), ("state", None), ("state", Some("made up")), ("code", Some("made up"))] {
        let begun = begin(&s, &t).await;
        let mut answer = agree(&t, &begun, "eu_a");
        answer.retain(|a| a.0 != change.0);
        answer.extend(change.1.map(|c| (change.0, c.to_owned())));
        assert_eq!(back(&s, &answer).await, "error=failed", "{change:?}");
    }
    let begun = begin(&s, &t).await;
    let answer = agree(&t, &begun, "eu_a");
    db::query("UPDATE member_turns SET expires_at = 1").execute(&s.state.db).await.unwrap();
    assert_eq!(back(&s, &answer).await, "error=failed", "too late");
    let odd = [
        (json!({ "iss": "https://another.example" }), "at+jwt"),
        (json!({ "aud": "client-2" }), "at+jwt"),
        (json!({ "client_id": "client-2" }), "at+jwt"),
        (json!({ "exp": now_ms() / 1000 - 600 }), "at+jwt"),
        (json!({ "sub": "us_somebody-who-works-there" }), "at+jwt"),
        (json!({}), "JWT"),
    ];
    for change in odd {
        *t.odd.lock().unwrap() = change.clone();
        let begun = begin(&s, &t).await;
        assert_eq!(back(&s, &agree(&t, &begun, "eu_a")).await, "error=failed", "{change:?}");
    }
    let kept: i64 = db::query_scalar("SELECT COUNT(*) FROM member_answers").fetch_one(&s.state.db).await.unwrap();
    assert_eq!(kept, 0);
}

#[tokio::test]
async fn without_the_settings_it_is_off_and_the_rest_works() {
    let s = Server::member(None).await;
    assert_eq!(s.get("", "/v1/methods").await["tachyon"], json!(false));
    assert_eq!(s.post("", "/v1/member/start", json!({ "challenge": "00".repeat(32) })).await.0, 503);
    assert_eq!(back(&s, &[("state", "x".into()), ("code", "y".into())]).await, "error=failed");
    let a = s.join("aoi").await;
    assert_eq!(s.get(&a.token, "/v1/keys").await["tachyon"], json!(false));
    assert_eq!(s.call(&a.token, Method::GET, "/v1/member/account", Value::Null).await.0, 503);
    chat_server::look_now(&s.state).await;
    assert!(is_in(&s, &a).await);
}

#[tokio::test]
async fn whoever_leaves_there_is_gone_here_at_once() {
    let (s, t) = start().await;
    let (a, b) = (join(&s, &t, "eu_a", "aoi").await, join(&s, &t, "eu_b", "haru").await);
    let page = Url::parse(&text(&s.get(&a.token, "/v1/member/account").await["url"])).unwrap();
    assert!(page.as_str().starts_with(&format!("{}/account?", t.issuer)));
    assert_eq!(page.query_pairs().find(|q| q.0 == "redirect_uri").unwrap().1, CALLBACK);
    assert_eq!(back(&s, &[("account", "done".into())]).await, "account=done");
    // They only had a look at the page.
    assert_eq!(s.post(&a.token, "/v1/member/recheck", json!({})).await, (200, json!({ "left": false })));
    assert!(is_in(&s, &a).await);

    t.left.lock().unwrap().push("eu_a".into());
    // Tachyon has trouble: nobody is taken for gone.
    *t.broken.lock().unwrap() = true;
    assert_eq!(s.post(&a.token, "/v1/member/recheck", json!({})).await.0, 503);
    assert!(is_in(&s, &a).await);
    *t.broken.lock().unwrap() = false;
    assert_eq!(s.post(&a.token, "/v1/member/recheck", json!({})).await, (200, json!({ "left": true })));
    assert!(!is_in(&s, &a).await);
    assert!(is_in(&s, &b).await);
    assert_eq!(ticket(&s, &t, "eu_a").await["user"], Value::Null, "nothing leads to the old account");
}

#[tokio::test]
async fn whoever_leaves_from_another_app_is_found() {
    let (s, t) = start().await;
    let (a, b, c) = (join(&s, &t, "eu_a", "aoi").await, join(&s, &t, "eu_unknown", "haru").await, s.join("yui").await);
    // Of a directory from before, about which this one knows nothing.
    db::query("INSERT INTO logins (kind, subject, user_id) VALUES ('tachyon', 'eud_0/eu_c', ?)").bind(&c.id).execute(&s.state.db).await.unwrap();
    assert_eq!(s.get(&a.token, "/v1/keys").await["tachyon"], true);
    assert_eq!(s.get(&c.token, "/v1/keys").await["tachyon"], false, "they leave here, as Tachyon's page would not end this account");
    t.left.lock().unwrap().extend(["eu_a".into(), "eu_c".into()]);
    chat_server::look_now(&s.state).await;
    assert!(!is_in(&s, &a).await);
    assert!(is_in(&s, &b).await, "someone Tachyon does not know has not left");
    assert!(is_in(&s, &c).await);
    chat_server::look_now(&s.state).await;
    let asked = t.asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 1, "not every time");
    assert!(!asked[0].contains("eu_c"));
    // Hours later, and Tachyon has trouble.
    db::query("UPDATE member_look SET at = 1").execute(&s.state.db).await.unwrap();
    *t.broken.lock().unwrap() = true;
    chat_server::look_now(&s.state).await;
    assert!(is_in(&s, &b).await);
    assert_eq!(t.asked.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn databases_from_before_members_take_them_and_keep_their_logins() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("server.db");
    let open = || State::open(path.to_str().unwrap(), None, Sms::Off, vec![], Push::new(Way::Off));
    let state = open().await.unwrap();
    state.db.acquire().await.unwrap().run(
        "INSERT INTO users (id, handle, name, kind) VALUES ('u', 'aoi', 'x', 'human');
         DROP TABLE logins;
         CREATE TABLE logins (
           kind TEXT NOT NULL CHECK (kind IN ('phone', 'apple', 'google')), subject TEXT NOT NULL, user_id TEXT NOT NULL REFERENCES users(id),
           PRIMARY KEY (kind, subject), UNIQUE (user_id, kind)
         );
         INSERT INTO logins VALUES ('apple', 'person-1', 'u'), ('google', '1', 'u');",
    )
    .unwrap();
    drop(state);
    // Twice, since every start looks.
    for n in 0..2 {
        let state = open().await.unwrap();
        let kept: Vec<String> = db::query_scalar("SELECT subject FROM logins WHERE user_id = 'u' AND kind <> 'tachyon' ORDER BY kind").fetch_all(&state.db).await.unwrap();
        assert_eq!(kept, ["person-1", "1"]);
        if n == 0 {
            db::query("INSERT INTO logins (kind, subject, user_id) VALUES ('tachyon', 'eud_1/eu_a', 'u')").execute(&state.db).await.unwrap();
        }
    }
}

#[tokio::test]
async fn photos_go_with_whoever_left_them() {
    let (s, t) = start().await;
    let (a, b) = (join(&s, &t, "eu_a", "aoi").await, join(&s, &t, "eu_b", "haru").await);
    let room = s.befriend(&a, &b, "haru").await;
    let names = ["a".repeat(32), "b".repeat(32), "c".repeat(32)];
    let put = |who: &Person, name: &str| s.http.put(format!("http://{}/v1/mls/rooms/{room}/files/{name}", s.base)).bearer_auth(&who.token).body(vec![7u8; 100]).send();
    assert_eq!(put(&a, &names[0]).await.unwrap().status(), 200);
    assert_eq!(put(&b, &names[1]).await.unwrap().status(), 200);
    // Left under an account that this one was begun anew from.
    db::query("INSERT INTO users (id, handle, name, kind, closed_at, successor) VALUES ('old', '~old', 'x', 'human', 1, ?)").bind(&a.id).execute(&s.state.db).await.unwrap();
    db::query("INSERT INTO files (id, room_id, user_id, size, at) VALUES (?, ?, 'old', 1, 1)").bind(&names[2]).bind(&room).execute(&s.state.db).await.unwrap();
    let kept = || {
        let Files::Memory(all) = &s.state.files else { panic!() };
        let mut names: Vec<String> = all.lock().unwrap().keys().cloned().collect();
        names.sort();
        names
    };
    chat_server::look_now(&s.state).await;
    let known = || async { db::query_scalar::<String>("SELECT id FROM files ORDER BY id").fetch_all(&s.state.db).await.unwrap() };
    assert_eq!(known().await, names, "nobody has left");
    t.left.lock().unwrap().push("eu_a".into());
    assert_eq!(s.post(&a.token, "/v1/member/recheck", json!({})).await.1["left"], json!(true));
    chat_server::look_now(&s.state).await;
    assert_eq!(kept(), [names[1].clone()]);
    assert_eq!(known().await, [names[1].clone()]);
}
