//! What the QR codes of the apps and of bots point to, so that a phone's own camera can read them.
//! With the app on the phone, the phone opens the app and never asks this server. Everybody else gets a
//! page. What matters in a code comes after the `#`, which no browser sends: neither this server
//! nor anything in front of it can see or keep it. So the pages must not load or run anything.
use axum::{
    http::{header, StatusCode},
    response::{Html, IntoResponse, Response},
    Json,
};
use serde_json::{json, Value};

use crate::clock;

/// A page of this server. `title` and `body` are HTML already.
pub fn page(status: StatusCode, title: &str, body: &str) -> Response {
    let html = format!(
        "<!DOCTYPE html><html lang=\"ja\"><head><meta charset=\"utf-8\"><title>{title}</title>\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><meta name=\"robots\" content=\"noindex\">\
         <meta property=\"og:title\" content=\"{title}\"><style>\
         :root{{color-scheme:light dark}}body{{margin:0;min-height:100dvh;display:grid;place-content:center;justify-items:center;\
         gap:20px;padding:24px;box-sizing:border-box;text-align:center;font:17px/1.7 system-ui,sans-serif}}\
         h1{{font-size:26px;line-height:1.4;margin:0;overflow-wrap:anywhere}}p{{margin:0;max-width:24em}}\
         a{{background:#1769e0;color:#fff;text-decoration:none;font-weight:600;padding:13px 36px;border-radius:14px}}\
         small{{max-width:26em;font-size:14px;opacity:.75}}</style></head><body><h1>{title}</h1>{body}</body></html>"
    );
    let headers = [
        (header::CACHE_CONTROL, "no-store"),
        (header::REFERRER_POLICY, "no-referrer"),
        (header::CONTENT_SECURITY_POLICY, "default-src 'none'; style-src 'unsafe-inline'; frame-ancestors 'none'; base-uri 'none'"),
    ];
    (status, headers, Html(html)).into_response()
}

/// The code of a new device. It is not secret, but letting a stranger's device in would be fatal.
pub async fn device() -> Response {
    page(
        StatusCode::OK,
        "新しい端末の追加",
        "<p>この QR コードは、今使っている端末のアプリで読み取ります。「アカウント」→「スマホを替える・なくした」→「新しい端末を追加」を開いてください。</p>\
         <small>人から送られてきたリンクなら、使わないでください。</small>",
    )
}

/// The code of a bot. Whoever has it first can become the owner.
pub async fn bot() -> Response {
    page(
        StatusCode::OK,
        "ボットの追加",
        "<p>この QR コードは、アプリで読み取ります。「アカウント」→「ボット」→「ボットを追加」を開いてください。</p>\
         <small>人から送られてきたリンクなら、使わないでください。このページのアドレスは、人に見せないでください。</small>",
    )
}

/// Tells iOS which app opens these links, and no other app can claim them. Apple's servers fetch it.
pub async fn apple() -> Response {
    match (clock::setting("APPLE_TEAM_ID"), clock::setting("APPLE_BUNDLE_ID")) {
        (Some(team), Some(bundle)) => Json(association(&team, &bundle)).into_response(),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

fn association(team: &str, bundle: &str) -> Value {
    json!({ "applinks": { "details": [{
        "appIDs": [format!("{team}.{bundle}")],
        "components": [{ "/": "/i/*" }, { "/": "/d" }, { "/": "/b" }],
    }] } })
}

/// The same for Android. A phone asks once, when the app is installed.
pub async fn android() -> Response {
    match (clock::setting("ANDROID_PACKAGE"), clock::setting("ANDROID_CERTS")) {
        (Some(package), Some(certs)) => Json(statement(&package, &certs)).into_response(),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

/// `certs`: the SHA-256 fingerprints of the keys that sign the app, with commas between them.
fn statement(package: &str, certs: &str) -> Value {
    json!([{
        "relation": ["delegate_permission/common.handle_all_urls"],
        "target": {
            "namespace": "android_app",
            "package_name": package,
            "sha256_cert_fingerprints": certs.split(',').map(str::trim).filter(|c| !c.is_empty()).collect::<Vec<_>>(),
        },
    }])
}

#[cfg(test)]
mod tests {
    #[test]
    fn android_hears_of_every_key() {
        let told = super::statement("app.example", "AA:01, BB:02,");
        assert_eq!(told[0]["relation"][0], "delegate_permission/common.handle_all_urls");
        assert_eq!(told[0]["target"]["package_name"], "app.example");
        assert_eq!(told[0]["target"]["sha256_cert_fingerprints"], serde_json::json!(["AA:01", "BB:02"]));
    }

    #[test]
    fn only_the_links_open_the_app() {
        let told = super::association("TEAM", "app.example");
        let app = &told["applinks"]["details"][0];
        assert_eq!(app["appIDs"][0], "TEAM.app.example");
        assert_eq!(app["components"].as_array().unwrap().iter().map(|c| c["/"].as_str().unwrap()).collect::<Vec<_>>(), ["/i/*", "/d", "/b"]);
    }
}
