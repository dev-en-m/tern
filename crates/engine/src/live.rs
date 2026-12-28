use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::Response;

const CHECK: Duration = Duration::from_millis(50);

#[derive(Debug, Clone, Default)]
pub struct Live(Arc<State>);

#[derive(Debug, Default)]
struct State {
    stopped: AtomicBool,
    response: Mutex<Option<Response>>,
}

impl Live {
    pub fn stop(&self) {
        self.0.stopped.store(true, Ordering::Relaxed);
    }

    pub fn view<T>(&self, show: impl FnOnce(&Response) -> T) -> Option<T> {
        self.0.response.lock().unwrap().as_ref().map(show)
    }

    fn stopped(&self) -> bool {
        self.0.stopped.load(Ordering::Relaxed)
    }
}

pub(crate) fn is_stream(content_type: Option<&str>) -> bool {
    content_type.is_some_and(|text| {
        let kind = text.split(';').next().unwrap_or_default().trim();
        kind.eq_ignore_ascii_case("text/event-stream")
    })
}

fn is_timeout(error: &std::io::Error) -> bool {
    error
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<reqwest::Error>())
        .is_some_and(reqwest::Error::is_timeout)
}

pub(crate) fn read(
    mut source: impl Read + Send + 'static,
    response: Response,
    start: Instant,
    live: Option<&Live>,
    timeout: Duration,
) -> Response {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let mut buffer = [0; 8192];
        loop {
            let piece = match source.read(&mut buffer) {
                Ok(0) => return,
                Ok(count) => buffer[..count].to_vec(),
                Err(error) if is_timeout(&error) => Vec::new(),
                Err(_) => return,
            };
            if sender.send(piece).is_err() {
                return;
            }
        }
    });
    let shared = live.cloned().unwrap_or_default();
    let opened = Instant::now();
    let current = || shared.0.response.lock().unwrap();
    *current() = Some(response);
    while !shared.stopped() && (live.is_some() || opened.elapsed() < timeout) {
        let piece = match receiver.recv_timeout(CHECK) {
            Ok(piece) => piece,
            Err(RecvTimeoutError::Timeout) => Vec::new(),
            Err(RecvTimeoutError::Disconnected) => break,
        };
        for response in current().iter_mut() {
            response.body.extend_from_slice(&piece);
            response.size_bytes = response.body.len();
            response.duration = start.elapsed();
        }
    }
    let ended = current().take();
    ended.expect("the loop keeps the response")
}
