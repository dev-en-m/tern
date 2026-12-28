use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use collection::{Auth, AuthField, HttpDetails};
use reqwest::Url;
use reqwest::blocking::Response;
use reqwest::header::WWW_AUTHENTICATE;

use crate::authorization::random;
use crate::hash::{Hash, hash, hmac};
use crate::{EngineError, asks_for_login, dynamic, request_error};

const SIGNATURE: &[u8] = b"NTLMSSP\0";
const FLAGS: u32 = 0x0008_8205;
const TARGET_INFO: u32 = 0x0080_0000;
const SECONDS_FROM_1601: u64 = 11_644_473_600;
const MAX_LOGINS: usize = 10;

struct Login<'a> {
    username: &'a str,
    password: &'a str,
    domain: &'a str,
}

struct Challenge {
    server: [u8; 8],
    info: Vec<u8>,
}

impl Challenge {
    fn parse(text: &str) -> Option<Self> {
        let data = STANDARD.decode(text).ok()?;
        if !data.starts_with(SIGNATURE) || data.get(8..12)? != 2u32.to_le_bytes() {
            return None;
        }
        let length = data
            .get(40..42)
            .map_or(0, |b| usize::from(b[0]) | usize::from(b[1]) << 8);
        let info = if length == 0 {
            Vec::new()
        } else {
            let start = u32::from_le_bytes(data.get(44..48)?.try_into().ok()?) as usize;
            data.get(start..)?.get(..length)?.to_vec()
        };
        Some(Self {
            server: data.get(24..32)?.try_into().ok()?,
            info,
        })
    }

    fn time(&self) -> Option<[u8; 8]> {
        let mut rest = self.info.as_slice();
        while let [a, b, c, d, more @ ..] = rest {
            let length = usize::from(*c) | usize::from(*d) << 8;
            let value = more.get(..length)?;
            if [*a, *b] == [7, 0] {
                return value.try_into().ok();
            }
            rest = &more[length..];
        }
        None
    }

    fn answer(&self, login: &Login, nonce: &[u8], now: [u8; 8]) -> String {
        let secret = hash(Hash::Md4, &wide(login.password));
        let name = login.username.to_uppercase() + login.domain;
        let key = hmac(Hash::Md5, &secret, &wide(&name));
        let proof = |data: &[u8]| {
            let mut out = hmac(Hash::Md5, &key, &[&self.server, data].concat());
            out.extend(data);
            out
        };
        let time = self.time().unwrap_or(now);
        let start = [1, 1, 0, 0, 0, 0, 0, 0];
        let blob = [&start, &time[..], nonce, &[0; 4], &self.info, &[0; 4]].concat();
        let parts = [
            proof(nonce),
            proof(&blob),
            wide(login.domain),
            wide(login.username),
            Vec::new(),
            Vec::new(),
        ];
        let mut head = [SIGNATURE, &3u32.to_le_bytes()].concat();
        let mut body = Vec::new();
        for part in parts {
            let length = (part.len() as u16).to_le_bytes();
            head.extend([length, length].concat());
            head.extend((64 + body.len() as u32).to_le_bytes());
            body.extend(part);
        }
        head.extend((FLAGS | TARGET_INFO).to_le_bytes());
        head.extend(body);
        format!("NTLM {}", STANDARD.encode(head))
    }
}

fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn hello() -> String {
    let mut data = [SIGNATURE, &1u32.to_le_bytes(), &FLAGS.to_le_bytes()].concat();
    data.extend([0; 16]);
    format!("NTLM {}", STANDARD.encode(data))
}

fn offer(response: &Response) -> Option<String> {
    let headers = response.headers().get_all(WWW_AUTHENTICATE).iter();
    let texts: Vec<_> = headers.filter_map(|header| header.to_str().ok()).collect();
    texts
        .iter()
        .flat_map(|text| text.split(','))
        .find_map(|part| {
            let mut words = part.split_whitespace();
            words.next()?.eq_ignore_ascii_case("ntlm").then_some(())?;
            Some(words.next().unwrap_or_default().to_string())
        })
}

fn time_now() -> [u8; 8] {
    ((dynamic::now_ms() + SECONDS_FROM_1601 * 1000) * 10_000).to_le_bytes()
}

pub fn answer(
    http: &HttpDetails,
    method: &str,
    url: &Url,
    mut response: Response,
    mut send: impl FnMut(&Url, String) -> Result<Response, EngineError>,
) -> Result<Response, EngineError> {
    let Some(AuthField::Known(Auth::Ntlm {
        username: Some(username),
        password,
        domain,
    })) = &http.auth
    else {
        return Ok(response);
    };
    let login = Login {
        username,
        password: password.as_deref().unwrap_or_default(),
        domain: domain.as_deref().unwrap_or_default(),
    };
    let mut last = None;
    for _ in 0..MAX_LOGINS {
        let target = response.url().clone();
        if username.is_empty()
            || !asks_for_login(method, url, &response)
            || offer(&response).is_none()
            || last.as_ref() == Some(&target)
        {
            break;
        }
        response.bytes().map_err(request_error)?;
        response = send(&target, hello())?;
        let Some(challenge) = offer(&response).and_then(|text| Challenge::parse(&text)) else {
            break;
        };
        response.bytes().map_err(request_error)?;
        let nonce = hash(Hash::Md5, random()?.as_bytes());
        response = send(&target, challenge.answer(&login, &nonce[..8], time_now()))?;
        last = Some(target);
    }
    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::path::Path;
    use std::process::Command;
    use std::sync::{Arc, Mutex};
    use std::thread;

    use crate::Options;

    const SERVER: [u8; 8] = [0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef];
    const LOGIN: Login = Login {
        username: "User",
        password: "Password",
        domain: "Domain",
    };

    fn info(time: bool) -> Vec<u8> {
        let mut info = Vec::new();
        for (kind, text) in [(2u16, "Domain"), (1, "Server")] {
            info.extend(kind.to_le_bytes());
            info.extend((2 * text.len() as u16).to_le_bytes());
            info.extend(wide(text));
        }
        if time {
            info.extend([7, 0, 8, 0, 9, 9, 9, 9, 9, 9, 9, 9]);
        }
        info.extend([0; 4]);
        info
    }

    fn challenge(info: &[u8]) -> String {
        let mut data = [SIGNATURE, &2u32.to_le_bytes(), &[0; 8]].concat();
        data.extend((FLAGS | TARGET_INFO).to_le_bytes());
        data.extend(SERVER);
        data.extend([0; 8]);
        let length = (info.len() as u16).to_le_bytes();
        data.extend([length, length].concat());
        data.extend(48u32.to_le_bytes());
        data.extend(info);
        STANDARD.encode(data)
    }

    fn part(message: &str, index: usize) -> Vec<u8> {
        let data = STANDARD
            .decode(message.strip_prefix("NTLM ").unwrap())
            .unwrap();
        let at = 12 + 8 * index;
        let length = usize::from(u16::from_le_bytes([data[at], data[at + 1]]));
        let start = u32::from_le_bytes(data[at + 4..at + 8].try_into().unwrap()) as usize;
        data[start..start + length].to_vec()
    }

    fn hex(data: &[u8]) -> String {
        data.iter().map(|b| format!("{b:02x}")).collect()
    }

    #[test]
    fn the_ntlm_example_of_microsoft() {
        let found = Challenge::parse(&challenge(&info(false))).unwrap();
        assert_eq!(found.server, SERVER);
        let message = found.answer(&LOGIN, &[0xaa; 8], [0; 8]);
        assert_eq!(
            hex(&part(&message, 0)),
            "86c35097ac9cec102554764a57cccc19aaaaaaaaaaaaaaaa"
        );
        assert_eq!(
            hex(&part(&message, 1)[..16]),
            "68cd0ab851e51c96aabc927bebef6a1c"
        );
        assert_eq!(part(&message, 2), wide("Domain"));
        assert_eq!(part(&message, 3), wide("User"));
    }

    #[test]
    fn the_time_of_the_server_is_used() {
        let found = Challenge::parse(&challenge(&info(true))).unwrap();
        let blob = part(&found.answer(&LOGIN, &[0xaa; 8], [0; 8]), 1);
        assert_eq!(blob[24..32], [9; 8]);
        let time = |info: &[u8]| {
            let info = info.to_vec();
            Challenge {
                server: SERVER,
                info,
            }
            .time()
        };
        assert_eq!(time(&[1, 0, 9, 0, 1]), None);
        assert_eq!(time(&[]), None);
    }

    #[test]
    fn broken_challenges() {
        let encode = |data: &[u8]| STANDARD.encode(data);
        assert!(Challenge::parse("*").is_none());
        assert!(Challenge::parse(&encode(b"other")).is_none());
        assert!(Challenge::parse(&encode(b"NTLMSSP\0\x03\0\0\0")).is_none());
        let whole = STANDARD.decode(challenge(&info(false))).unwrap();
        assert!(Challenge::parse(&encode(&whole[..60])).is_none());
        assert!(Challenge::parse(&encode(&whole[..20])).is_none());
        let short = Challenge::parse(&encode(&whole[..32])).unwrap();
        assert!(short.info.is_empty());
    }

    fn is_right(message: &str) -> bool {
        let expected = Challenge {
            server: SERVER,
            info: Vec::new(),
        };
        let data = part(message, 1);
        let key = hmac(
            Hash::Md5,
            &hash(Hash::Md4, &wide(LOGIN.password)),
            &wide(&(LOGIN.username.to_uppercase() + LOGIN.domain)),
        );
        let proof = hmac(Hash::Md5, &key, &[&expected.server, &data[16..]].concat());
        part(message, 2) == wide("Domain")
            && part(message, 3) == wide("User")
            && proof == data[..16]
    }

    type Log = Arc<Mutex<Vec<String>>>;

    fn serve(stream: TcpStream, log: Log) {
        let mut reader = BufReader::new(stream);
        let (mut asked, mut open) = (false, false);
        loop {
            let (mut path, mut auth, mut length) = (String::new(), String::new(), 0);
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 {
                    return;
                }
                let line = line.trim_end();
                if path.is_empty() {
                    path = line.split(' ').nth(1).unwrap().to_string();
                } else if let Some((name, value)) = line.split_once(": ") {
                    match name.to_lowercase().as_str() {
                        "authorization" => auth = value.to_string(),
                        "content-length" => length = value.parse().unwrap(),
                        _ => {}
                    }
                } else {
                    break;
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            let kind = match auth
                .strip_prefix("NTLM ")
                .map(|t| STANDARD.decode(t).unwrap()[8])
            {
                Some(1) => "hello",
                Some(3) if asked && is_right(&auth) => {
                    open = true;
                    "right"
                }
                Some(_) => "wrong",
                None => "none",
            };
            log.lock()
                .unwrap()
                .push(format!("{path} {kind} {}", String::from_utf8_lossy(&body)));
            asked = kind == "hello" && path != "/broken";
            let (status, more) = match (kind, open, path.as_str()) {
                ("hello", _, "/broken") => (401, "WWW-Authenticate: NTLM broken\r\n".to_string()),
                ("hello", ..) => (
                    401,
                    format!("WWW-Authenticate: NTLM {}\r\n", challenge(&info(true))),
                ),
                ("right", _, "/start") => (302, "Location: /end\r\n".to_string()),
                ("right", ..) => (200, String::new()),
                _ => (
                    401,
                    "WWW-Authenticate: Negotiate\r\nWWW-Authenticate: Basic realm=a, NTLM\r\n"
                        .to_string(),
                ),
            };
            open = false;
            let text = format!("HTTP/1.1 {status} X\r\n{more}Content-Length: 4\r\n\r\nbody");
            reader.get_mut().write_all(text.as_bytes()).unwrap();
        }
    }

    fn server() -> (String, Log) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let log = Log::default();
        let shared = log.clone();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let log = shared.clone();
                thread::spawn(move || serve(stream.unwrap(), log));
            }
        });
        (address, log)
    }

    fn request(url: &str, auth: &str, more: &str) -> HttpDetails {
        let text = format!("url: {url}\nauth: {{type: ntlm, {auth}}}\n{more}");
        serde_saphyr::from_str(&text).unwrap()
    }

    fn run(url: &str, auth: &str, more: &str) -> u16 {
        let http = request(url, auth, more);
        crate::send(&http, Path::new("."), &Options::default())
            .unwrap()
            .status
    }

    fn take(log: &Log) -> Vec<String> {
        std::mem::take(&mut *log.lock().unwrap())
    }

    const RIGHT: &str = "username: User, password: Password, domain: Domain";

    #[test]
    fn ntlm_answers_on_one_connection() {
        let (address, log) = server();
        let more = "method: POST\nheaders: [{name: Authorization, value: own}]\nbody: {type: text, data: hi}";
        assert_eq!(run(&address, RIGHT, more), 200);
        assert_eq!(take(&log), ["/ none hi", "/ hello hi", "/ right hi"]);
        for _ in 0..100 {
            assert_eq!(run(&address, RIGHT, ""), 200);
        }
    }

    #[test]
    fn ntlm_stops_after_a_wrong_login() {
        let (address, log) = server();
        assert_eq!(run(&address, "username: User, password: wrong", ""), 401);
        assert_eq!(take(&log), ["/ none ", "/ hello ", "/ wrong "]);
        assert_eq!(run(&format!("{address}/broken"), RIGHT, ""), 401);
        assert_eq!(take(&log), ["/broken none ", "/broken hello "]);
        assert_eq!(run(&address, "username: ''", ""), 401);
        assert_eq!(run(&address, "password: a", ""), 401);
        assert_eq!(take(&log), ["/ none ", "/ none "]);
    }

    #[test]
    fn ntlm_signs_in_again_after_a_redirect() {
        let (address, log) = server();
        assert_eq!(run(&format!("{address}/start"), RIGHT, ""), 200);
        let found = take(&log);
        assert_eq!(
            found[2..],
            ["/start right ", "/end wrong ", "/end hello ", "/end right "]
        );
    }

    #[test]
    fn ntlm_in_a_curl_command() {
        let (address, log) = server();
        let http = request(&address, RIGHT, "method: GET");
        let copy = crate::to_curl(&http, Path::new("."), &Options::default(), &BTreeSet::new());
        let text = copy.unwrap().0;
        assert!(text.contains("--ntlm"), "{text}");
        let (imported, ignored) = collection::from_curl(&text).unwrap();
        assert!(ignored.is_empty(), "{ignored:?}");
        assert_eq!(imported.auth, http.auth);
        let line = format!("{text} --silent --max-time 10 --output /dev/null");
        let status = Command::new("sh").args(["-c", &line]).status().unwrap();
        assert!(status.success(), "{text}");
        assert_eq!(take(&log).last().unwrap(), "/ right ");
        let http = request(&address, "username: a, password: b", "");
        let copy = crate::to_curl(&http, Path::new("."), &Options::default(), &BTreeSet::new());
        let text = copy.unwrap().0;
        assert!(text.contains("--user a:b"), "{text}");
        assert_eq!(collection::from_curl(&text).unwrap().0.auth, http.auth);
    }
}
