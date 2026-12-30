use axum::{extract::{ConnectInfo, Request}, http::StatusCode, middleware::{from_fn, Next}, response::{IntoResponse, Response}};
use chat_server::{app, google, operators, spawn_timer, Apns, Fcm, Files, Push, Signer, Sms, State, TrialPhone, Way};
use std::net::{IpAddr, SocketAddr};

/// `chat-server operator add NAME`, `remove NAME` or `list`. Also while the server runs.
async fn operator(db: &str) -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(2).collect();
    let state = State::open(db, None, Sms::Off, vec![], Push::new(Way::Off)).await?;
    match &args.iter().map(|a| a.trim()).collect::<Vec<_>>()[..] {
        ["add", name] if !name.is_empty() => match operators::add(&state, name).await? {
            Some(key) => println!("{name} さんの鍵（この1回だけ表示します）:\n{key}"),
            None => return Err("その名前は使われています".into()),
        },
        ["remove", name] => {
            if !operators::remove(&state, name).await? {
                return Err("その名前の運営者はいません".into());
            }
        }
        ["list"] => operators::names(&state).await?.iter().for_each(|name| println!("{name}")),
        _ => return Err("使い方: chat-server operator add 名前 | remove 名前 | list".into()),
    }
    Ok(())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    let db = std::env::var("DATABASE_PATH").unwrap_or_else(|_| "neutrino.db".into());
    // A container is told only the port, and has to be reachable from outside itself.
    let addr = std::env::var("BIND").or_else(|_| std::env::var("PORT").map(|port| format!("0.0.0.0:{port}"))).unwrap_or_else(|_| "127.0.0.1:8787".into());
    if std::env::args().nth(1).as_deref() == Some("operator") {
        return operator(&db).await;
    }
    let ai = match anthropic::Client::from_env() {
        Ok(client) => Some(client),
        Err(error) => {
            tracing::warn!(%error, "AI is off: no Claude credentials");
            None
        }
    };
    // Off unless asked for, so that codes never end up in a real server's log by accident.
    let sms = match std::env::var("SMS").as_deref() {
        Ok("log") if addr.starts_with("127.0.0.1:") => Sms::Log,
        Ok("log") => return Err("SMS=log prints sign-in codes, so it only works on 127.0.0.1".into()),
        _ => Sms::Off,
    };
    let set = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
    let signers = Signer::all(set);
    // The text of the key itself, or where it is.
    let key = |name: &str| match (set(name), set(&format!("{name}_FILE"))) {
        (Some(key), _) => Ok(Some(key)),
        (None, Some(file)) => std::fs::read_to_string(file).map(Some),
        (None, None) => Ok(None),
    };
    let apns = match key("APNS_KEY")? {
        Some(key) => {
            let need = |name: &str| set(name).ok_or(format!("the key for notifications also needs {name}"));
            let host = set("APNS_HOST").unwrap_or_else(|| "https://api.sandbox.push.apple.com".into());
            Some(Apns::new(&host, &need("APNS_TOPIC")?, &need("APNS_KEY_ID")?, &need("APNS_TEAM_ID")?, &key)?)
        }
        None => None,
    };
    let fcm = key("FCM_KEY")?.map(|key| Fcm::new(google::HOST, &key)).transpose()?;
    let push = match (apns, fcm, set("PUSH_FILE")) {
        (None, None, Some(file)) if addr.starts_with("127.0.0.1:") => Way::File(file.into()),
        (None, None, Some(_)) => return Err("PUSH_FILE is for development, so it only works on 127.0.0.1".into()),
        (None, None, None) => Way::Off,
        (apple, google, _) => Way::Real { apple, google },
    };
    let files = match set("FILES_DIR") {
        Some(folder) => Files::folder(folder.into())?,
        None => {
            tracing::warn!("photos are off: set FILES_DIR");
            Files::Off
        }
    };
    let state = State::open(&db, ai, sms, signers, Push::new(push)).await?.with_files(files);
    if matches!(state.sms, Sms::Off) && state.signers.is_empty() && state.member.is_none() {
        tracing::warn!("nobody can sign in: set SMS=log for development, or APPLE_BUNDLE_ID, GOOGLE_CLIENT_ID or MEMBER_ISSUER");
    }
    spawn_timer(state.clone());
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    tracing::info!(%addr, "listening");
    // Development only: a second address for one real phone, and for nobody else.
    if let (Ok(bind), Ok(phone)) = (std::env::var("DEVICE_BIND"), std::env::var("DEVICE_IP")) {
        let phone: IpAddr = phone.parse()?;
        let only = move |ConnectInfo(from): ConnectInfo<SocketAddr>, mut request: Request, next: Next| async move {
            tracing::info!(from = %from.ip(), path = request.uri().path(), "from the phone's side");
            if from.ip() != phone {
                return StatusCode::FORBIDDEN.into_response();
            }
            request.extensions_mut().insert(TrialPhone);
            let response: Response = next.run(request).await;
            response
        };
        let listener = tokio::net::TcpListener::bind(&bind).await?;
        let service = app(state.clone()).layer(from_fn(only)).into_make_service_with_connect_info::<SocketAddr>();
        tracing::warn!(%bind, %phone, "development only: also listening for one phone");
        tokio::spawn(async move { axum::serve(listener, service).await });
    }
    // For those who answer reports. Never on the address that the apps use.
    if let Some(bind) = set("OPERATORS_BIND") {
        let listener = tokio::net::TcpListener::bind(&bind).await?;
        tracing::info!(%bind, "listening for operators");
        let service = operators::app(state.clone());
        tokio::spawn(async move { axum::serve(listener, service).await });
    }
    let stopped = std::sync::Arc::new(tokio::sync::Notify::new());
    let (stop, last) = (stopped.clone(), state.clone());
    let serve = axum::serve(listener, app(state)).with_graceful_shutdown(async move {
        asked_to_stop().await;
        tracing::info!("stopping");
        stop.notify_one();
    });
    // Whoever stops this server waits ten seconds at most.
    let late = async {
        stopped.notified().await;
        last.hub.close();
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    };
    tokio::select! {
        served = serve => served?,
        () = late => tracing::warn!("some requests took too long"),
    }
    chat_server::wind_up(&last).await;
    Ok(())
}

/// Ctrl-C, or what a container is sent before it is taken away.
async fn asked_to_stop() {
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("signals");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = term.recv() => {}
    }
}
