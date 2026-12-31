//! Starting, running and stopping the server.

use std::convert::Infallible;
use std::io;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc as threads;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use std::{path, thread};

use axum::Router;
use axum::extract::{State as Extract, WebSocketUpgrade};
use axum::http::{HeaderMap, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get};
use axum::serve::ListenerExt;
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::{task, time};
use tracing::{info, warn};

use crate::config::{Config, Limits};
use crate::connection::{self, Context};
use crate::demo;
use crate::engine::{self, Job, SharedView, View};
use crate::keys::Keys;
use crate::saving::{self, Saving};
use crate::store::{self, Loaded, State, Store, StoreError};

#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error(
        "cannot listen on {0}: open mode only allows localhost addresses such as 127.0.0.1. Use access keys to listen on others"
    )]
    NotLocal(SocketAddr),
    #[error("cannot listen on {address}: {error}")]
    Listen {
        address: SocketAddr,
        error: io::Error,
    },
    #[error(transparent)]
    Store(#[from] StoreError),
}

#[derive(Debug, thiserror::Error)]
pub enum ServerError {
    #[error("the engine failed, so the data can no longer be trusted")]
    Engine,
    #[error("the last changes could not be saved: {0}")]
    Store(#[from] StoreError),
    #[error("the saver failed, so the data can no longer be saved")]
    Saver,
    #[error("the server stopped accepting connections")]
    Listener,
}

/// Every connection holds a buffer of this size, even when it is quiet. The
/// library's 128 KiB would take 1.3 GB for 10,000 clients, and is slower too.
const READ_BUFFER: usize = 4 * 1024;

/// How long the server waits for things. The defaults are part of the protocol,
/// so only tests should change them.
#[derive(Debug, Clone, Copy)]
pub struct Timings {
    /// For `auth` to arrive.
    pub auth: Duration,
    /// Between pings.
    pub ping: Duration,
    /// Before a silent client is cut off.
    pub silence: Duration,
    /// For a client to answer when the server closes the connection.
    pub linger: Duration,
    /// For every connection to close when the server stops. Saving the data after
    /// that takes as long as it needs.
    pub shutdown: Duration,
    /// For one save, before writes are refused.
    pub save: Duration,
}

impl Default for Timings {
    fn default() -> Self {
        Self {
            auth: Duration::from_secs(10),
            ping: Duration::from_secs(20),
            silence: Duration::from_secs(40),
            linger: Duration::from_secs(1),
            shutdown: Duration::from_secs(5),
            save: Duration::from_secs(30),
        }
    }
}

/// Changes the access keys of a running server.
pub struct KeyControl {
    /// Does not keep the engine running.
    jobs: mpsc::WeakSender<Job>,
    keys: watch::Sender<Arc<Keys>>,
}

/// Open mode decides who can connect at all, so it cannot change while running.
#[derive(Debug, thiserror::Error)]
#[error("changing between open mode and access keys needs a restart")]
pub struct ModeChanged;

impl KeyControl {
    /// Replaces all keys. Clients whose key is gone or opens other paths now are
    /// disconnected, and the others notice nothing.
    pub async fn replace(&mut self, keys: Keys) -> Result<(), ModeChanged> {
        if keys.is_open() != self.keys.borrow().is_open() {
            return Err(ModeChanged);
        }
        let keys = Arc::new(keys);
        // The engine has to know first. A client that is disconnected must not
        // have its `onDisconnect` writes checked with the old keys, and one
        // with a new key must not be refused.
        if let Some(jobs) = self.jobs.upgrade() {
            let _ = jobs.send(Job::Keys(Arc::clone(&keys))).await;
        }
        self.keys.send_replace(keys);
        Ok(())
    }
}

/// A server that has its data and its port, and is ready to run.
pub struct Server {
    loaded: Loaded,
    /// `None` if the data is kept in memory only.
    store: Option<Store>,
    listener: TcpListener,
    address: SocketAddr,
    keys: watch::Sender<Arc<Keys>>,
    limits: Limits,
    timings: Timings,
    jobs: mpsc::Sender<Job>,
    waiting: mpsc::Receiver<Job>,
}

/// What every connection shares.
struct Shared {
    jobs: mpsc::Sender<Job>,
    view: SharedView,
    keys: watch::Receiver<Arc<Keys>>,
    stopping: watch::Receiver<bool>,
    /// Every connection holds a copy, so the server knows when all are gone.
    open: mpsc::Sender<Infallible>,
    limits: Limits,
    timings: Timings,
    connections: AtomicU64,
    saving: Arc<Saving>,
}

impl Server {
    /// Loads the saved data, and then takes the port.
    pub async fn bind(config: &Config) -> Result<Self, StartError> {
        let address = config.listen;
        if config.keys.is_open() && !address.ip().is_loopback() {
            return Err(StartError::NotLocal(address));
        }
        let (store, loaded) = match config.data.clone() {
            Some(folder) => {
                let opening = task::spawn_blocking(move || {
                    let opened = Store::open(&folder);
                    let path = path::absolute(&folder).unwrap_or(folder);
                    info!("the data is in {}", path.display());
                    opened
                });
                let (store, loaded) = opening.await.expect("opening the data does not panic")?;
                (Some(store), loaded)
            }
            None => (None, Loaded::default()),
        };
        let failed = |error| StartError::Listen { address, error };
        let listener = TcpListener::bind(address).await.map_err(failed)?;
        let address = listener.local_addr().map_err(failed)?;
        let (jobs, waiting) = mpsc::channel(engine::QUEUE);
        Ok(Self {
            loaded,
            store,
            listener,
            address,
            keys: watch::Sender::new(Arc::new(config.keys.clone())),
            limits: config.limits,
            timings: Timings::default(),
            jobs,
            waiting,
        })
    }

    #[must_use]
    pub fn with_timings(mut self, timings: Timings) -> Self {
        self.timings = timings;
        self
    }

    /// For changing the keys while the server runs.
    pub fn key_control(&self) -> KeyControl {
        KeyControl {
            jobs: self.jobs.downgrade(),
            keys: self.keys.clone(),
        }
    }

    /// The address in use. If the config asks for port 0, this has the real one.
    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// Runs until `stop` completes, then finishes the waiting requests and
    /// closes every connection, and saves the data one last time.
    pub async fn run(self, stop: impl Future<Output = ()>) -> Result<(), ServerError> {
        // If the engine panics, `ended` is dropped, and `engine` gets an error.
        let (ended, mut engine) = oneshot::channel();
        let (waiting, limits, loaded) = (self.waiting, self.limits, self.loaded);
        let engine_jobs = self.jobs.downgrade();
        let memory_only = self.store.is_none();
        let saving = Arc::new(Saving::default());
        let (states, mut saver) = match self.store {
            Some(store) => {
                let (states, saver) =
                    start_saver(store, self.jobs.downgrade(), Arc::clone(&saving))?;
                tokio::spawn(saving::watch(Arc::downgrade(&saving), self.timings.save));
                (Some(states), Some(saver))
            }
            None => (None, None),
        };
        let keys = Arc::clone(&self.keys.borrow());
        let (open_mode, key_count) = (keys.is_open(), keys.count());
        let Loaded {
            database,
            on_disconnect,
        } = loaded;
        let view = SharedView::new(View::new(database, keys).into());
        let (engine_view, engine_saving) = (Arc::clone(&view), Arc::clone(&saving));
        thread::Builder::new()
            .name("engine".into())
            .spawn(move || {
                engine::run(
                    waiting,
                    &engine_view,
                    limits,
                    on_disconnect,
                    engine_saving,
                    states,
                );
                let _ = ended.send(());
            })
            .map_err(|_| ServerError::Engine)?;
        let (stopper, mut stopping) = watch::channel(false);
        let (open, mut all_closed) = mpsc::channel(1);
        let mut routes = Router::new()
            .route("/ws", any(connect))
            .route("/health", get(health));
        if open_mode {
            routes = routes.merge(demo::routes());
        }
        let app = routes.with_state(Arc::new(Shared {
            jobs: self.jobs,
            view,
            keys: self.keys.subscribe(),
            stopping: stopping.clone(),
            open,
            limits: self.limits,
            timings: self.timings,
            connections: AtomicU64::new(0),
            saving,
        }));
        // Small messages should leave at once instead of waiting for more.
        let listener = self.listener.tap_io(|stream| {
            let _ = stream.set_nodelay(true);
        });
        let mut accepting = tokio::spawn(
            axum::serve(listener, app)
                .with_graceful_shutdown(async move { connection::stopped(&mut stopping).await })
                .into_future(),
        );
        info!("listening on ws://{address}/ws", address = self.address);
        if open_mode {
            info!(
                "try the demo at http://{address}/demo",
                address = self.address
            );
            warn!("open mode: any program on this computer can read and change the data");
        } else {
            info!("{key_count} access keys");
        }
        if !self.address.ip().is_loopback() {
            warn!("other computers can connect, so provide HTTPS with a proxy to keep keys secret");
        }
        if memory_only {
            warn!("data is kept in memory only, and is lost when the server stops");
        }

        tokio::select! {
            _ = &mut engine => return Err(ServerError::Engine),
            _ = &mut accepting => return Err(ServerError::Listener),
            Err(error) = saved(&mut saver) => return Err(error),
            () = stop => {}
        }

        info!("stopping");
        stopper.send_replace(true);
        let finished = time::timeout(self.timings.shutdown, async {
            let _ = (&mut accepting).await;
            all_closed.recv().await;
        })
        .await;
        if finished.is_err() {
            accepting.abort();
            warn!("some connections did not close in time");
            if let Some(jobs) = engine_jobs.upgrade() {
                let _ = jobs.send(Job::Stop).await;
            }
        }
        // Otherwise nothing can send requests any more, so the engine ends by
        // itself. The data has to be saved, however long that takes.
        engine.await.map_err(|_| ServerError::Engine)?;
        saved(&mut saver).await?;
        info!("stopped");
        Ok(())
    }
}

type Saver = oneshot::Receiver<Result<(), StoreError>>;

/// Starts the thread that saves the data. It says how it ended.
fn start_saver(
    store: Store,
    jobs: mpsc::WeakSender<Job>,
    saving: Arc<Saving>,
) -> Result<(threads::Sender<State>, Saver), ServerError> {
    let (states, waiting) = threads::channel();
    let (ended, saver) = oneshot::channel();
    thread::Builder::new()
        .name("saver".into())
        .spawn(move || {
            let _ = ended.send(store::run(store, &jobs, &waiting, &saving));
        })
        .map_err(|_| ServerError::Saver)?;
    Ok((states, saver))
}

/// Completes when the saver has ended. Without one, there is nothing to save.
async fn saved(saver: &mut Option<Saver>) -> Result<(), ServerError> {
    match saver {
        Some(saver) => Ok(saver.await.map_err(|_| ServerError::Saver)??),
        None => Ok(()),
    }
}

/// For monitoring. A server that takes no writes still answers reads, so this is
/// no reason to restart it.
async fn health(Extract(shared): Extract<Arc<Shared>>) -> Response {
    match shared.saving.problem() {
        None => "ok".into_response(),
        Some(problem) => (StatusCode::SERVICE_UNAVAILABLE, problem.message()).into_response(),
    }
}

async fn connect(
    Extract(shared): Extract<Arc<Shared>>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    // With keys, a page can do nothing without one, wherever it comes from.
    if shared.keys.borrow().is_open() && !is_local_page(&headers) {
        warn!("refused a connection from a web page that is not on localhost");
        let message = "only pages on localhost can connect in open mode";
        return (StatusCode::FORBIDDEN, message).into_response();
    }
    let context = Context {
        number: shared.connections.fetch_add(1, Ordering::Relaxed) + 1,
        jobs: shared.jobs.clone(),
        view: Arc::clone(&shared.view),
        keys: shared.keys.clone(),
        stopping: shared.stopping.clone(),
        limits: shared.limits,
        timings: shared.timings,
    };
    let (number, jobs) = (context.number, context.jobs.clone());
    let open = shared.open.clone();
    upgrade
        .read_buffer_size(READ_BUFFER)
        .max_message_size(shared.limits.message_bytes)
        .max_frame_size(shared.limits.message_bytes)
        .on_upgrade(async move |socket| {
            // In a task of its own, so that the engine hears about the end
            // even if the connection's code fails.
            let _ = tokio::spawn(connection::run(socket, context)).await;
            let _ = jobs.send(Job::Left { client: number }).await;
            drop(open);
        })
}

/// Browsers always say which page opens a WebSocket, and let any page do so.
/// Other programs usually send no `Origin`, and are allowed.
fn is_local_page(headers: &HeaderMap) -> bool {
    headers.get_all(header::ORIGIN).iter().all(|origin| {
        let page = origin
            .to_str()
            .ok()
            .and_then(|text| text.parse::<Uri>().ok());
        let host = page.as_ref().and_then(Uri::host);
        matches!(host, Some("localhost" | "127.0.0.1" | "[::1]"))
    })
}

/// The time now, in milliseconds since 1970-01-01 UTC.
pub(crate) fn unix_time() -> u64 {
    let time = SystemTime::now().duration_since(UNIX_EPOCH);
    time.unwrap_or_default().as_millis() as u64
}

#[cfg(test)]
mod tests {
    use tokio::sync::Semaphore;

    use super::*;
    use crate::client::{Client, Slot};
    use crate::engine::Command;

    #[test]
    fn only_local_pages_are_allowed() {
        let allowed = |origin: &str| {
            let origin = (header::ORIGIN, origin.parse().unwrap());
            is_local_page(&HeaderMap::from_iter([origin]))
        };
        assert!(is_local_page(&HeaderMap::new()));
        for origin in [
            "http://localhost",
            "http://localhost:3000",
            "https://127.0.0.1:8443",
            "http://[::1]:5173",
        ] {
            assert!(allowed(origin), "{origin}");
        }
        for origin in [
            "https://example.com",
            "http://localhost.example.com",
            "http://example.com/localhost",
            "http://localhost@example.com",
            "http://192.168.1.5",
            "null",
            "",
        ] {
            assert!(!allowed(origin), "{origin}");
        }
    }

    #[tokio::test]
    async fn the_server_stops_if_the_engine_fails() {
        let config = Config {
            listen: "127.0.0.1:0".parse().unwrap(),
            data: None,
            ..Config::default()
        };
        let server = Server::bind(&config).await.unwrap();
        let (client, _outgoing) = Client::new(1, Limits::default());
        let slots = Arc::new(Semaphore::new(1));
        let job = Job::Request {
            id: 1,
            command: Command::Fail,
            client,
            slot: Slot::new(slots.try_acquire_owned().unwrap()),
        };
        server.jobs.try_send(job).ok().unwrap();
        let result = time::timeout(Duration::from_secs(5), server.run(std::future::pending()));
        assert!(matches!(result.await, Ok(Err(ServerError::Engine))));
    }
}
