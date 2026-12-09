//! Host-pumped dispatcher: main-thread work runs only when the host calls [EmbeddedDispatcher::run_main],
//! background work runs on a small thread pool, timers on a timer thread.

use gpui::{PlatformDispatcher, Priority, RunnableVariant as Runnable};
use parking_lot::{Condvar, Mutex};
use std::{
    cmp::Ordering,
    collections::{BinaryHeap, VecDeque},
    sync::{
        Arc,
        mpsc::{Sender, channel},
    },
    thread::{self, ThreadId},
    time::{Duration, Instant},
};

struct Timed {
    at: Instant,
    seq: u64,
    runnable: Runnable,
}
impl PartialEq for Timed {
    fn eq(&self, other: &Self) -> bool {
        self.at == other.at && self.seq == other.seq
    }
}
impl Eq for Timed {}
impl PartialOrd for Timed {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Timed {
    fn cmp(&self, other: &Self) -> Ordering {
        // BinaryHeap is a max-heap: invert so the earliest deadline pops first.
        other.at.cmp(&self.at).then_with(|| other.seq.cmp(&self.seq))
    }
}

#[derive(Default)]
struct Timers {
    heap: BinaryHeap<Timed>,
    seq: u64,
}

pub(crate) struct EmbeddedDispatcher {
    main_thread: ThreadId,
    main_queue: Mutex<VecDeque<Runnable>>,
    background: Mutex<Sender<Runnable>>,
    timers: Arc<(Mutex<Timers>, Condvar)>,
    waker: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

impl EmbeddedDispatcher {
    pub(crate) fn new() -> Arc<Self> {
        let (tx, rx) = channel::<Runnable>();
        let rx = Arc::new(std::sync::Mutex::new(rx));
        let workers = thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(2, 8);
        for i in 0..workers {
            let rx = rx.clone();
            thread::Builder::new()
                .name(format!("gpui-embedded-bg-{i}"))
                .spawn(move || {
                    loop {
                        let next = rx.lock().unwrap().recv();
                        match next {
                            Ok(runnable) => {
                                runnable.run();
                            }
                            Err(_) => break,
                        }
                    }
                })
                .expect("spawn gpui background worker");
        }
        let timers: Arc<(Mutex<Timers>, Condvar)> = Arc::default();
        {
            let timers = timers.clone();
            thread::Builder::new()
                .name("gpui-embedded-timers".into())
                .spawn(move || {
                    let (lock, cvar) = &*timers;
                    let mut state = lock.lock();
                    loop {
                        let now = Instant::now();
                        match state.heap.peek().map(|t| t.at) {
                            Some(at) if at <= now => {
                                let timed = state.heap.pop().unwrap();
                                drop(state);
                                timed.runnable.run();
                                state = lock.lock();
                            }
                            Some(at) => {
                                cvar.wait_for(&mut state, at - now);
                            }
                            None => {
                                cvar.wait(&mut state);
                            }
                        }
                    }
                })
                .expect("spawn gpui timer thread");
        }
        Arc::new(Self {
            main_thread: thread::current().id(),
            main_queue: Mutex::new(VecDeque::new()),
            background: Mutex::new(tx),
            timers,
            waker: Mutex::new(None),
        })
    }

    pub(crate) fn set_waker(&self, waker: Option<Arc<dyn Fn() + Send + Sync>>) {
        *self.waker.lock() = waker;
    }

    /// Run queued main-thread work for at most [budget]. Returns how many runnables ran.
    pub(crate) fn run_main(&self, budget: Duration) -> usize {
        debug_assert!(self.is_main_thread());
        let start = Instant::now();
        let mut ran = 0;
        loop {
            let next = self.main_queue.lock().pop_front();
            let Some(runnable) = next else { break };
            runnable.run();
            ran += 1;
            if start.elapsed() >= budget {
                break;
            }
        }
        ran
    }

    pub(crate) fn has_pending_main(&self) -> bool {
        !self.main_queue.lock().is_empty()
    }
}

impl PlatformDispatcher for EmbeddedDispatcher {
    fn is_main_thread(&self) -> bool {
        thread::current().id() == self.main_thread
    }

    fn dispatch(&self, runnable: Runnable, _priority: Priority) {
        let _ = self.background.lock().send(runnable);
    }

    fn dispatch_on_main_thread(&self, runnable: Runnable, _priority: Priority) {
        self.main_queue.lock().push_back(runnable);
        if let Some(waker) = self.waker.lock().clone() {
            waker();
        }
    }

    fn dispatch_after(&self, duration: Duration, runnable: Runnable) {
        let (lock, cvar) = &*self.timers;
        let mut state = lock.lock();
        state.seq += 1;
        let seq = state.seq;
        state.heap.push(Timed { at: Instant::now() + duration, seq, runnable });
        cvar.notify_one();
    }

    fn spawn_realtime(&self, f: Box<dyn FnOnce() + Send>) {
        thread::Builder::new().name("gpui-embedded-realtime".into()).spawn(f).expect("spawn gpui realtime thread");
    }
}
