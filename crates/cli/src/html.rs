use crate::report::{Entry, Message, Totals, escape};

const STYLE: &str = "
:root { color-scheme: light dark; --line: #8886; --good: #1a7f37; --bad: #d1242f; }
@media (prefers-color-scheme: dark) { :root { --good: #4ac26b; --bad: #ff7b72; } }
body { font: 14px/1.5 system-ui, sans-serif; max-width: 960px; margin: 2rem auto; padding: 0 1rem; }
h1 { font-size: 1.4rem; margin: 0; }
h2 { font-size: .9rem; margin: 1rem 0 .3rem; }
details { border: 1px solid var(--line); border-radius: 6px; margin: .5rem 0; padding: .5rem .8rem; }
summary { cursor: pointer; overflow-wrap: anywhere; }
pre { background: #8881; border-radius: 4px; margin: 0; padding: .5rem; white-space: pre-wrap; overflow-wrap: anywhere; }
ul { list-style: none; margin: 0; padding: 0; }
.passed b, .good { color: var(--good); }
.failed b, .bad { color: var(--bad); }
#only:checked ~ details:not(.failed) { display: none; }
";

pub struct Head<'a> {
    pub collection: &'a str,
    pub environment: &'a str,
    pub time: &'a str,
}

fn message(title: &str, message: &Message, page: &mut String) {
    if !message.headers.is_empty() {
        let headers = message.headers.iter();
        let lines: Vec<_> = headers.map(|(n, v)| format!("{n}: {v}")).collect();
        let lines = escape(&lines.join("\n"));
        page.push_str(&format!("<h2>{title} headers</h2>\n<pre>{lines}</pre>\n"));
    }
    if let Some(body) = message.body.as_ref().filter(|body| !body.is_empty()) {
        let body = escape(body);
        page.push_str(&format!("<h2>{title} body</h2>\n<pre>{body}</pre>\n"));
    }
}

fn entry(entry: &Entry, page: &mut String) {
    let (class, mark) = match (entry.failed(), &entry.skipped) {
        (true, _) => ("failed", "✗"),
        (false, Some(_)) => ("skipped", "–"),
        (false, None) => ("passed", "✓"),
    };
    let time = entry.duration.map(|d| format!(" ({} ms)", d.as_millis()));
    page.push_str(&format!(
        "<details class=\"{class}\">\n<summary><b>{mark}</b> {}: {}{}</summary>\n",
        escape(&entry.label),
        escape(&entry.status),
        time.unwrap_or_default()
    ));
    if let Some(error) = &entry.error {
        let error = escape(error);
        page.push_str(&format!(
            "<h2>Error</h2>\n<pre class=\"bad\">{error}</pre>\n"
        ));
    }
    if !entry.tests.is_empty() {
        page.push_str("<h2>Tests</h2>\n<ul>\n");
        for test in &entry.tests {
            let name = escape(&test.name);
            page.push_str(&match &test.failure {
                None => format!("<li><span class=\"good\">✓</span> {name}</li>\n"),
                Some(text) => format!(
                    "<li><span class=\"bad\">✗</span> {name}. {}</li>\n",
                    escape(text)
                ),
            });
        }
        page.push_str("</ul>\n");
    }
    if let Some(request) = &entry.request {
        let line = escape(&format!("{} {}", request.method, request.url));
        page.push_str(&format!("<h2>Request</h2>\n<pre>{line}</pre>\n"));
        message("Request", &request.message, page);
    }
    if let Some(response) = &entry.response {
        message("Response", &response.message, page);
    }
    page.push_str("</details>\n");
}

pub fn html(entries: &[Entry], totals: &Totals, head: &Head) -> String {
    let title = escape(head.collection);
    let environment = match head.environment {
        "" => String::new(),
        name => format!("Environment: {}. ", escape(name)),
    };
    let mut page = format!(
        "<!DOCTYPE html>
<html lang=\"en\">
<head>
<meta charset=\"utf-8\">
<meta name=\"viewport\" content=\"width=device-width\">
<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'\">
<title>{title}: Tern report</title>
<style>{STYLE}</style>
</head>
<body>
<h1>{title}</h1>
<p>{environment}{}. Tern {}.</p>
<p>Requests: {} passed, {} failed, {} skipped<br>
Tests: {} passed, {} failed</p>
<input type=\"checkbox\" id=\"only\"> <label for=\"only\">Show only failed requests</label>
",
        head.time,
        env!("CARGO_PKG_VERSION"),
        totals.passed,
        totals.failed,
        totals.skipped,
        totals.tests_passed,
        totals.tests_failed,
    );
    for item in entries {
        entry(item, &mut page);
    }
    page.push_str("</body>\n</html>\n");
    page
}
