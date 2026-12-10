//! Boxed tokio spawns, so tokio's task code is compiled once for the crate's network tasks
//! (and folded with the controller's and the streams crate's identical type under LTO)
//! rather than once for each kind of task. One allocation per spawn, a few per song.

use std::future::Future;
use std::pin::Pin;

use tokio::runtime::Handle;
use tokio::task::JoinHandle;

/// `rt.spawn(task)`, boxed.
pub(crate) fn spawn_boxed(
    rt: &Handle,
    task: impl Future<Output = ()> + Send + 'static,
) -> JoinHandle<()> {
    rt.spawn(Box::pin(task) as Pin<Box<dyn Future<Output = ()> + Send>>)
}
