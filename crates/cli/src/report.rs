use std::fmt;
use std::time::Duration;

use engine::EngineError;
use runner::Outcome;
use script::ConsoleLine;
use serde_json::json;

use crate::mask::Mask;

pub struct Test {
    pub name: String,
    pub failure: Option<String>,
}

pub struct Entry {
    pub label: String,
    pub status: String,
    pub duration: Option<Duration>,
    pub error: Option<String>,
    pub skipped: Option<String>,
    pub console: Vec<ConsoleLine>,
    pub tests: Vec<Test>,
    pub request: Option<Request>,
    pub response: Option<Response>,
}

pub struct Request {
    pub method: String,
    pub url: String,
    pub message: Message,
}

pub struct Response {
    pub status: u16,
    pub status_text: String,
    pub size: usize,
    pub message: Message,
}

pub struct Message {
    pub headers: Vec<(String, String)>,
    pub body: Option<String>,
}

#[derive(Default)]
pub struct Skip {
    pub all_headers: bool,
    pub headers: Vec<String>,
    pub request_body: bool,
    pub response_body: bool,
    pub body: bool,
}

impl Skip {
    fn message(
        &self,
        headers: &[(String, String)],
        body: &[u8],
        skip_body: bool,
        mask: &Mask,
    ) -> Message {
        let skipped = |name: &str| {
            let mut names = self.headers.iter();
            self.all_headers || names.any(|n| n.eq_ignore_ascii_case(name))
        };
        let headers = headers.iter().filter(|(name, _)| !skipped(name));
        let body = || match std::str::from_utf8(body) {
            Ok(text) => mask.apply(text),
            Err(_) => format!("({} bytes of binary data)", body.len()),
        };
        Message {
            headers: headers
                .map(|(name, value)| (name.clone(), mask.header(name, value)))
                .collect(),
            body: (!skip_body && !self.body).then(body),
        }
    }
}

impl Entry {
    pub fn new(label: String, result: Result<Outcome, String>, skip: &Skip, mask: &Mask) -> Self {
        let outcome = match result {
            Ok(outcome) => outcome,
            Err(reason) => {
                return Self {
                    label,
                    status: format!("Skipped: {reason}"),
                    duration: None,
                    error: None,
                    skipped: Some(reason),
                    console: Vec::new(),
                    tests: Vec::new(),
                    request: None,
                    response: None,
                };
            }
        };
        let status = mask.apply(&outcome.status());
        let request = outcome.sent.map(|sent| Request {
            url: mask.apply(&sent.url),
            message: skip.message(&sent.headers, &sent.body, skip.request_body, mask),
            method: sent.method,
        });
        let response = outcome.result.as_ref().ok().map(|response| Response {
            status: response.status,
            status_text: response.status_text.clone(),
            size: response.size_bytes,
            message: skip.message(&response.headers, &response.body, skip.response_body, mask),
        });
        let (duration, error, skipped) = match outcome.result {
            Ok(response) => (Some(response.duration), outcome.script_error, None),
            Err(error @ EngineError::Skipped) => (None, None, Some(error.to_string())),
            Err(error) => (None, Some(error.to_string()), None),
        };
        Self {
            label,
            status,
            duration,
            error: error.map(|e| mask.apply(&e)),
            skipped,
            console: outcome
                .console
                .into_iter()
                .map(|line| ConsoleLine {
                    text: mask.apply(&line.text),
                    ..line
                })
                .collect(),
            tests: outcome
                .tests
                .into_iter()
                .map(|check| Test {
                    name: mask.apply(&check.name),
                    failure: match check.outcome {
                        script::Outcome::Passed => None,
                        script::Outcome::Failed => Some(mask.apply(&check.detail)),
                        script::Outcome::Unsupported => {
                            Some("The operator is not supported.".into())
                        }
                    },
                })
                .collect(),
            request,
            response,
        }
    }

    fn failures(&self) -> usize {
        self.tests.iter().filter(|t| t.failure.is_some()).count()
    }

    pub fn failed(&self) -> bool {
        self.error.is_some() || self.failures() > 0
    }
}

pub struct Totals {
    pub passed: usize,
    pub failed: usize,
    pub skipped: usize,
    pub tests_passed: usize,
    pub tests_failed: usize,
}

impl Totals {
    pub fn new(entries: &[Entry]) -> Self {
        let failed = entries.iter().filter(|e| e.failed()).count();
        let skipped = entries
            .iter()
            .filter(|e| e.skipped.is_some() && !e.failed());
        let skipped = skipped.count();
        let tests: usize = entries.iter().map(|e| e.tests.len()).sum();
        let tests_failed = entries.iter().map(Entry::failures).sum();
        Self {
            passed: entries.len() - failed - skipped,
            failed,
            skipped,
            tests_passed: tests - tests_failed,
            tests_failed,
        }
    }

    fn requests(&self) -> usize {
        self.passed + self.failed + self.skipped
    }
}

impl fmt::Display for Totals {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(
            f,
            "\nRequests: {} passed, {} failed, {} skipped\nTests: {} passed, {} failed",
            self.passed, self.failed, self.skipped, self.tests_passed, self.tests_failed
        )
    }
}

pub fn escape(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '&' => "&amp;".into(),
            '<' => "&lt;".into(),
            '>' => "&gt;".into(),
            '"' => "&quot;".into(),
            '\n' | '\r' | '\t' => format!("&#{};", c as u32),
            '\0'..' ' | '\u{fffe}' | '\u{ffff}' => '\u{fffd}'.into(),
            _ => c.into(),
        })
        .collect()
}

fn counts(entries: &[Entry]) -> String {
    let errors = entries.iter().filter(|e| e.error.is_some()).count();
    let skipped = entries.iter().filter(|e| e.skipped.is_some()).count();
    let tests: usize = entries.iter().map(|e| e.tests.len()).sum();
    let failures: usize = entries.iter().map(Entry::failures).sum();
    let time: Duration = entries.iter().filter_map(|e| e.duration).sum();
    format!(
        "tests=\"{}\" failures=\"{failures}\" errors=\"{errors}\" skipped=\"{skipped}\" time=\"{:.3}\"",
        tests + errors + skipped,
        time.as_secs_f64()
    )
}

pub fn junit(entries: &[Entry]) -> String {
    let mut xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<testsuites {}>\n",
        counts(entries)
    );
    for entry in entries {
        let label = escape(&entry.label);
        xml.push_str(&format!(
            "  <testsuite name=\"{label}\" {}>\n",
            counts(std::slice::from_ref(entry))
        ));
        let problem = |kind, text: &Option<String>| text.clone().map(|text| (kind, text));
        let tests = entry
            .tests
            .iter()
            .map(|t| (t.name.as_str(), problem("failure", &t.failure)));
        let request = problem("error", &entry.error)
            .or(problem("skipped", &entry.skipped))
            .map(|problem| ("request", Some(problem)));
        for (name, problem) in tests.chain(request) {
            let name = escape(name);
            xml.push_str(&format!(
                "    <testcase classname=\"{label}\" name=\"{name}\""
            ));
            match problem {
                None => xml.push_str("/>\n"),
                Some((kind, text)) => xml.push_str(&format!(
                    "><{kind} message=\"{}\"/></testcase>\n",
                    escape(&text)
                )),
            }
        }
        xml.push_str("  </testsuite>\n");
    }
    xml.push_str("</testsuites>\n");
    xml
}

fn headers(message: &Message) -> Vec<serde_json::Value> {
    let headers = message.headers.iter();
    headers
        .map(|(name, value)| json!({ "name": name, "value": value }))
        .collect()
}

pub fn json(entries: &[Entry], totals: &Totals) -> String {
    let requests: Vec<_> = entries
        .iter()
        .map(|entry| {
            json!({
                "name": entry.label,
                "status": entry.status,
                "durationMs": entry.duration.map(|d| d.as_millis() as u64),
                "error": entry.error,
                "skipped": entry.skipped,
                "tests": entry.tests.iter().map(|t| json!({
                    "name": t.name,
                    "passed": t.failure.is_none(),
                    "message": t.failure,
                })).collect::<Vec<_>>(),
                "request": entry.request.as_ref().map(|r| json!({
                    "method": r.method,
                    "url": r.url,
                    "headers": headers(&r.message),
                    "body": r.message.body,
                })),
                "response": entry.response.as_ref().map(|r| json!({
                    "status": r.status,
                    "statusText": r.status_text,
                    "sizeBytes": r.size,
                    "headers": headers(&r.message),
                    "body": r.message.body,
                })),
            })
        })
        .collect();
    let report = json!({
        "summary": {
            "requests": totals.requests(),
            "passed": totals.passed,
            "failed": totals.failed,
            "skipped": totals.skipped,
            "testsPassed": totals.tests_passed,
            "testsFailed": totals.tests_failed,
        },
        "requests": requests,
    });
    format!("{report:#}\n")
}
