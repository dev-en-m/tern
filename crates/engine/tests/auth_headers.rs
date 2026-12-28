use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::Path;
use std::thread;

use collection::HttpDetails;
use engine::{Options, send, to_curl};

fn values(auth: &str, name: &str) -> Vec<String> {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut data = Vec::new();
        let mut buffer = [0; 4096];
        while !data.ends_with(b"\r\n\r\n") {
            let count = stream.read(&mut buffer).unwrap();
            data.extend_from_slice(&buffer[..count]);
        }
        stream
            .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
            .unwrap();
        String::from_utf8(data).unwrap()
    });
    let http: HttpDetails = serde_saphyr::from_str(&format!(
        "url: {url}\nheaders:\n  - name: authorization\n    value: static\n  - name: x-key\n    value: static\nauth: {auth}\n"
    ))
    .unwrap();
    send(&http, Path::new("."), &Options::default()).unwrap();
    let (command, _) =
        to_curl(&http, Path::new("."), &Options::default(), &BTreeSet::new()).unwrap();
    let count = command.to_lowercase().matches(&format!("{name}: ")).count();
    let sent: Vec<String> = server
        .join()
        .unwrap()
        .lines()
        .filter_map(|line| line.split_once(": "))
        .filter(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.to_string())
        .collect();
    let user = usize::from(command.contains("--user"));
    assert_eq!(count + user, sent.len(), "{command}");
    sent
}

#[test]
fn auth_replaces_a_header_with_the_same_name() {
    let bearer = "{type: bearer, token: T}";
    assert_eq!(values(bearer, "authorization"), ["Bearer T"]);
    assert_eq!(values(bearer, "x-key"), ["static"]);
    let basic = "{type: basic, username: u, password: p}";
    assert_eq!(values(basic, "authorization"), ["Basic dTpw"]);
    let key = "{type: apikey, key: X-Key, value: K}";
    assert_eq!(values(key, "x-key"), ["K"]);
    assert_eq!(values(key, "authorization"), ["static"]);
    let query = "{type: apikey, key: x-key, value: K, placement: query}";
    assert_eq!(values(query, "x-key"), ["static"]);
}
