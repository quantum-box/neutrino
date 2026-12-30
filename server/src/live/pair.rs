use std::future::Future;

use axum::{extract::FromRequestParts, http::{header, request::Parts, StatusCode}, response::{IntoResponse, Response}};
use tokio::sync::mpsc;
use worker::{wasm_bindgen::{closure::Closure, JsCast, JsValue}, web_sys, WebSocket, WebSocketPair};

use crate::clock;

pub struct Upgrade;

impl<S: Sync> FromRequestParts<S> for Upgrade {
    type Rejection = StatusCode;
    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, StatusCode> {
        let asked = parts.headers.get(header::UPGRADE).is_some_and(|v| v.as_bytes().eq_ignore_ascii_case(b"websocket"));
        if asked { Ok(Self) } else { Err(StatusCode::UPGRADE_REQUIRED) }
    }
}

type Listener = Closure<dyn FnMut(JsValue)>;

pub struct Line {
    socket: WebSocket,
    heard: mpsc::UnboundedReceiver<Option<String>>,
    _listeners: [Listener; 3],
}

pub struct Closed;

pub fn open<F: Future<Output = ()> + 'static>(_: Upgrade, serve: impl FnOnce(Line) -> F + 'static) -> Response {
    let line = |socket: WebSocket| -> worker::Result<Line> {
        let (tell, heard) = mpsc::unbounded_channel();
        let on = |name: &str, read: fn(JsValue) -> Option<Option<String>>| -> worker::Result<Listener> {
            let tell = tell.clone();
            let listener: Listener = Closure::new(move |event| drop(read(event).map(|e| tell.send(e))));
            let target: &web_sys::EventTarget = socket.as_ref().unchecked_ref();
            target.add_event_listener_with_callback(name, listener.as_ref().unchecked_ref())?;
            Ok(listener)
        };
        let listeners = [
            // Anything but text means nothing here.
            on("message", |event| event.unchecked_into::<web_sys::MessageEvent>().data().as_string().map(Some))?,
            on("close", |_| Some(None))?,
            on("error", |_| Some(None))?,
        ];
        socket.accept()?;
        Ok(Line { socket, heard, _listeners: listeners })
    };
    let opened = WebSocketPair::new().and_then(|pair| Ok((pair.client, line(pair.server)?)));
    match opened {
        Ok((client, line)) => {
            drop(clock::spawn(serve(line)));
            let mut response = StatusCode::SWITCHING_PROTOCOLS.into_response();
            response.extensions_mut().insert(client);
            response
        }
        Err(error) => {
            tracing::error!(%error, "opening a connection");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

impl Line {
    pub async fn say(&mut self, text: String) -> Result<(), Closed> {
        self.socket.send_with_str(text).map_err(|_| Closed)
    }

    /// A ping cannot be sent from here, so this is a message that the apps do not know and pass over.
    pub async fn still_here(&mut self) -> Result<(), Closed> {
        self.say(r#"{"type":"still_here"}"#.into()).await
    }

    /// None when the other side is gone.
    pub async fn hear(&mut self) -> Option<String> {
        self.heard.recv().await.flatten()
    }
}

impl Drop for Line {
    fn drop(&mut self) {
        let _ = self.socket.close(Some(1000), None::<&str>);
    }
}
