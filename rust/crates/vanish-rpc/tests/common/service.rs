//! The methods the scenarios call.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use vanish_rpc::{Cause, Exit, Pacing, Request, Service, Sink};

#[derive(Default)]
pub struct Counters {
    pub produced: AtomicU64,
    pub interrupted: AtomicU64,
    /// Handler futures that are still alive.
    pub running: AtomicU64,
}

#[derive(Default)]
pub struct TestService {
    pub counters: Arc<Counters>,
    /// Signalled by the `drop` method: the harness then cuts its connections.
    pub drop_connections: tokio::sync::watch::Sender<u64>,
    /// What the `note` method was sent, in the order it got its turn.
    pub noted: tokio::sync::Mutex<Vec<u64>>,
}

/// Counts a handler as cancelled unless it got to the end.
struct Guard {
    counters: Arc<Counters>,
    finished: bool,
}

impl Guard {
    fn new(counters: &Arc<Counters>) -> Self {
        counters.running.fetch_add(1, Ordering::SeqCst);
        Self {
            counters: Arc::clone(counters),
            finished: false,
        }
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.counters.running.fetch_sub(1, Ordering::SeqCst);
        if !self.finished {
            self.counters.interrupted.fetch_add(1, Ordering::SeqCst);
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Count {
    #[serde(default)]
    n: u64,
    #[serde(default)]
    size: usize,
    #[serde(default)]
    batch: Option<usize>,
    fail_after: Option<u64>,
    die_after: Option<u64>,
    /// For terminal streams: one event per entry, instead of `n` of `size`.
    #[serde(default)]
    sizes: Option<Vec<usize>>,
    /// Waits this long after the first value.
    #[serde(default)]
    pause: u64,
}

impl Count {
    async fn pause_after_first(&self, index: u64) {
        if index == 1 && self.pause > 0 {
            tokio::time::sleep(Duration::from_millis(self.pause)).await;
        }
    }
}

#[derive(Serialize)]
struct Item {
    i: u64,
    pad: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TerminalEvent {
    r#type: &'static str,
    thread_id: &'static str,
    terminal_id: &'static str,
    data: String,
}

#[derive(Serialize)]
struct Defect<'a> {
    name: &'static str,
    message: &'a str,
}

#[derive(Serialize)]
struct Failure {
    reason: &'static str,
    after: u64,
}

#[derive(Serialize)]
struct Stats {
    produced: u64,
    interrupted: u64,
}

#[derive(Deserialize)]
struct Ms {
    ms: u64,
}

fn payload<T: serde::de::DeserializeOwned>(request: &Request) -> T {
    serde_json::from_str(request.payload.get()).expect("test payload")
}

impl TestService {
    async fn count(&self, request: &Request, sink: &mut Sink) -> Exit {
        let count: Count = payload(request);
        let stop = count.fail_after.or(count.die_after).unwrap_or(count.n);
        let mut batch = Vec::new();
        for i in 0..stop.min(count.n) {
            count.pause_after_first(i).await;
            let item = Item {
                i,
                pad: "x".repeat(count.size),
            };
            batch.push(serde_json::value::to_raw_value(&item).expect("test item"));
            self.counters.produced.fetch_add(1, Ordering::SeqCst);
            if batch.len() >= count.batch.unwrap_or(1) {
                if sink.send(&batch).await.is_err() {
                    return Exit::void();
                }
                batch.clear();
            }
        }
        if sink.send(&batch).await.is_err() {
            return Exit::void();
        }
        if count.fail_after.is_some() {
            return Exit::fail(&Failure {
                reason: "stopped",
                after: stop,
            });
        }
        if count.die_after.is_some() {
            return Exit::die("boom");
        }
        Exit::void()
    }

    async fn terminal(&self, request: &Request, sink: &mut Sink) -> Exit {
        let count: Count = payload(request);
        let sizes = count
            .sizes
            .clone()
            .unwrap_or_else(|| vec![count.size; count.n as usize]);
        for (index, size) in sizes.into_iter().enumerate() {
            count.pause_after_first(index as u64).await;
            let mut data = format!("{index}:");
            data.extend(std::iter::repeat_n('y', size.saturating_sub(data.len())));
            let event = TerminalEvent {
                r#type: "output",
                thread_id: "thread-1",
                terminal_id: "default",
                data,
            };
            self.counters.produced.fetch_add(1, Ordering::SeqCst);
            if sink.send_item(&event).await.is_err() {
                break;
            }
        }
        Exit::void()
    }
}

impl Service for TestService {
    fn pacing(&self, tag: &str) -> Pacing {
        match tag {
            "terminal.attach" | "terminal.observe" => Pacing::Bytes,
            "orchestration.subscribeThread" => Pacing::Pipelined,
            _ => Pacing::Standard,
        }
    }

    fn keeps_order(&self, tag: &str) -> bool {
        tag == "note"
    }

    async fn call(self: Arc<Self>, request: Request, mut sink: Sink) -> Exit {
        let mut guard = Guard::new(&self.counters);
        let exit = match request.tag.as_str() {
            "echo" => Exit::success(&request.payload),
            "fail" => Exit::fail(&request.payload),
            "die" => {
                let value: Value = payload(&request);
                let defect = Defect {
                    name: "Error",
                    message: value["message"].as_str().expect("message"),
                };
                Exit::Failure {
                    cause: vec![Cause::Die {
                        defect: serde_json::value::to_raw_value(&defect).expect("defect"),
                    }],
                }
            }
            "panic" => panic!("handler panicked"),
            // Its place in the queue is what counts, as with the keys of a terminal.
            "note" => {
                let mut noted = self.noted.lock().await;
                noted.push(payload(&request));
                tokio::task::yield_now().await;
                Exit::void()
            }
            "sleep" => {
                let Ms { ms } = payload(&request);
                tokio::time::sleep(Duration::from_millis(ms)).await;
                Exit::success(&request.payload)
            }
            "stats" => Exit::success(&Stats {
                produced: self.counters.produced.load(Ordering::SeqCst),
                interrupted: self.counters.interrupted.load(Ordering::SeqCst),
            }),
            "drop" => {
                self.drop_connections.send_modify(|drops| *drops += 1);
                Exit::success(&Value::Null)
            }
            "count" | "orchestration.subscribeThread" => self.count(&request, &mut sink).await,
            "terminal.attach" | "terminal.observe" => self.terminal(&request, &mut sink).await,
            "forever" => match sink.send_item("started").await {
                Ok(()) => std::future::pending().await,
                Err(_) => Exit::void(),
            },
            other => Exit::unknown_tag(other),
        };
        guard.finished = true;
        exit
    }
}
