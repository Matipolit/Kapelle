//! tokio's spawns, for a task of any type: each only boxes what it is given
//! and hands tokio one type per result. tokio's own would be compiled again,
//! its whole machinery for a task, for every `async` block here (a tenth of
//! what the compiler had to do for this crate). A box and a call through a
//! pointer are little beside what spawning a task costs.

use std::pin::Pin;

use tokio::task::JoinHandle;

/// `tokio::spawn`.
#[track_caller]
pub fn spawn<T: Send + 'static>(future: impl Future<Output = T> + Send + 'static) -> JoinHandle<T> {
    let future: Pin<Box<dyn Future<Output = T> + Send>> = Box::pin(future);
    tokio::spawn(future)
}

/// `tokio::task::spawn_local`.
#[track_caller]
pub fn spawn_local<T: 'static>(future: impl Future<Output = T> + 'static) -> JoinHandle<T> {
    let future: Pin<Box<dyn Future<Output = T>>> = Box::pin(future);
    tokio::task::spawn_local(future)
}

/// `tokio::task::spawn_blocking`.
#[track_caller]
pub fn spawn_blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> JoinHandle<T> {
    let work: Box<dyn FnOnce() -> T + Send> = Box::new(work);
    tokio::task::spawn_blocking(work)
}
