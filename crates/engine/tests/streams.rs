use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use collection::HttpDetails;
use engine::{Live, Options, Response, send};

const SHORT: Duration = Duration::from_millis(200);

fn serve(
    head: &'static str,
    events: impl FnOnce(&mut TcpStream) + Send + 'static,
) -> (HttpDetails, Receiver<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (sender, closed) = mpsc::channel();
    thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let _ = stream.read(&mut [0; 4096]).unwrap();
        write!(stream, "HTTP/1.1 200 OK\r\n{head}\r\n\r\n").unwrap();
        events(&mut stream);
        while stream.write_all(b": wait\n").is_ok() {
            thread::sleep(Duration::from_millis(20));
        }
        sender.send(()).unwrap();
    });
    let http = serde_saphyr::from_str(&format!("url: http://127.0.0.1:{port}/\n")).unwrap();
    (http, closed)
}

fn options(timeout: Duration, live: Option<&Live>) -> Options {
    Options {
        timeout,
        live: live.cloned(),
        ..Options::default()
    }
}

fn text(response: &Response) -> String {
    String::from_utf8(response.body.clone()).unwrap()
}

#[test]
fn a_live_stream_shows_each_event_and_stops() {
    let (http, closed) = serve("content-type: Text/Event-Stream; charset=utf-8", |stream| {
        stream.write_all(b"data: 1\n\n").unwrap();
        thread::sleep(SHORT * 3);
        stream.write_all(b"data: 2\n\n").unwrap();
    });
    let live = Live::default();
    let options = options(SHORT, Some(&live));
    let start = Instant::now();
    let request = thread::spawn(move || send(&http, Path::new("."), &options));
    let mut seen_first = false;
    while !live.view(|r| text(r).contains("data: 2")).unwrap_or(false) {
        seen_first |= live.view(|r| text(r) == "data: 1\n\n") == Some(true);
        assert!(start.elapsed() < Duration::from_secs(10));
        thread::sleep(Duration::from_millis(5));
    }
    assert!(seen_first);
    assert!(!request.is_finished());
    live.stop();
    let response = request.join().unwrap().unwrap();
    assert_eq!(response.status, 200);
    assert!(text(&response).starts_with("data: 1\n\ndata: 2\n\n"));
    assert_eq!(response.size_bytes, response.body.len());
    assert!(response.duration >= SHORT * 3);
    assert_eq!(live.view(|_| ()), None);
    closed.recv_timeout(Duration::from_secs(5)).unwrap();
}

#[test]
fn a_stream_without_a_window_ends_after_the_timeout() {
    let (http, closed) = serve("content-type: text/event-stream", |stream| {
        stream.write_all(b"data: 1\n\n").unwrap();
    });
    let start = Instant::now();
    let response = send(&http, Path::new("."), &options(SHORT, None)).unwrap();
    assert!(start.elapsed() >= SHORT);
    assert!(text(&response).starts_with("data: 1\n\n"));
    closed.recv_timeout(Duration::from_secs(5)).unwrap();
}

#[test]
fn a_stream_keeps_its_text_when_the_server_ends_it() {
    for head in [
        "content-type: text/event-stream\r\nconnection: close",
        "content-type: text/event-stream\r\ncontent-length: 500",
    ] {
        let (http, _closed) = serve(head, |stream| {
            stream.write_all(b"data: 1\n\n").unwrap();
            stream.shutdown(std::net::Shutdown::Both).unwrap();
        });
        let start = Instant::now();
        let options = options(Duration::from_secs(20), Some(&Live::default()));
        let response = send(&http, Path::new("."), &options).unwrap();
        assert_eq!(text(&response), "data: 1\n\n");
        assert!(start.elapsed() < Duration::from_secs(10));
    }
}
