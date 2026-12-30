//! Waiting, and work on the side. On Cloudflare the time to wait comes from JavaScript.
use std::{future::Future, time::Duration};

use tokio::sync::oneshot;

/// What the server is told from outside: variables of the environment, there and on Cloudflare.
/// An empty one counts as missing.
pub fn setting(name: &str) -> Option<String> {
    #[cfg(not(target_arch = "wasm32"))]
    let value = std::env::var(name).ok();
    #[cfg(target_arch = "wasm32")]
    let value = crate::worker::setting(name);
    value.filter(|v| !v.is_empty())
}

#[cfg(not(target_arch = "wasm32"))]
pub async fn sleep(time: Duration) {
    tokio::time::sleep(time).await;
}

#[cfg(target_arch = "wasm32")]
pub async fn sleep(time: Duration) {
    worker::send::SendFuture::new(worker::Delay::from(time)).await;
}

/// None if it takes longer.
pub async fn within<T>(time: Duration, work: impl Future<Output = T>) -> Option<T> {
    tokio::select! {
        biased;
        done = work => Some(done),
        () = sleep(time) => None,
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn spawn<T: Send + 'static>(work: impl Future<Output = T> + Send + 'static) -> oneshot::Receiver<T> {
    let (tell, done) = oneshot::channel();
    tokio::spawn(async move { tell.send(work.await).ok() });
    done
}

#[cfg(target_arch = "wasm32")]
pub fn spawn<T: 'static>(work: impl Future<Output = T> + 'static) -> oneshot::Receiver<T> {
    let (tell, done) = oneshot::channel();
    worker::wasm_bindgen_futures::spawn_local(async move { drop(tell.send(work.await)) });
    done
}

/// For requests to others. In JavaScript these cannot move to another thread, and there is none.
#[cfg(not(target_arch = "wasm32"))]
pub fn here<F: Future>(work: F) -> F {
    work
}

#[cfg(target_arch = "wasm32")]
pub fn here<F: Future>(work: F) -> impl Future<Output = F::Output> + Send {
    worker::send::SendFuture::new(work)
}
