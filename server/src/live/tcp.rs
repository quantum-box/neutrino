use std::future::Future;

use axum::{extract::ws::{Message, WebSocket, WebSocketUpgrade}, response::Response};

pub type Upgrade = WebSocketUpgrade;

pub struct Line(WebSocket);

pub struct Closed;

pub fn open<F: Future<Output = ()> + Send + 'static>(upgrade: Upgrade, serve: impl FnOnce(Line) -> F + Send + 'static) -> Response {
    upgrade.on_upgrade(|socket| serve(Line(socket)))
}

impl Line {
    pub async fn say(&mut self, text: String) -> Result<(), Closed> {
        self.0.send(Message::Text(text.into())).await.map_err(|_| Closed)
    }

    pub async fn still_here(&mut self) -> Result<(), Closed> {
        self.0.send(Message::Ping(Default::default())).await.map_err(|_| Closed)
    }

    /// None when the other side is gone.
    pub async fn hear(&mut self) -> Option<String> {
        loop {
            match self.0.recv().await? {
                Ok(Message::Text(text)) => return Some(text.to_string()),
                Ok(Message::Close(_)) | Err(_) => return None,
                Ok(_) => {}
            }
        }
    }
}
