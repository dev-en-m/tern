use collection::{
    Auth, AuthField, Body, BodyField, HttpDetails, MultipartKind, MultipartValue, ParamKind,
    from_curl,
};

fn import(text: &str) -> HttpDetails {
    let (http, ignored) = from_curl(text).unwrap();
    assert!(ignored.is_empty(), "{ignored:?}");
    http
}

fn headers(http: &HttpDetails) -> Vec<(&str, &str)> {
    http.headers
        .iter()
        .map(|h| (h.name.as_str(), h.value.as_str()))
        .collect()
}

fn body(http: &HttpDetails) -> (&str, String) {
    let pairs = |data: &[collection::KeyValue]| {
        let list: Vec<String> = data
            .iter()
            .map(|e| format!("{}={}", e.name, e.value))
            .collect();
        list.join("|")
    };
    match &http.body {
        Some(BodyField::Known(Body::Json { data })) => ("json", data.clone()),
        Some(BodyField::Known(Body::Text { data })) => ("text", data.clone()),
        Some(BodyField::Known(Body::Xml { data })) => ("xml", data.clone()),
        Some(BodyField::Known(Body::FormUrlencoded { data })) => ("form", pairs(data)),
        Some(BodyField::Known(Body::MultipartForm { data })) => {
            let list: Vec<String> = data
                .iter()
                .map(|e| {
                    let (kind, value) = match (&e.kind, &e.value) {
                        (MultipartKind::Text, MultipartValue::One(value)) => ("text", value),
                        (MultipartKind::File, MultipartValue::Many(paths)) => ("file", &paths[0]),
                        other => panic!("{other:?}"),
                    };
                    let mime = e.content_type.as_deref().unwrap_or("-");
                    format!("{} {kind} {value} {mime}", e.name)
                })
                .collect();
            ("multipart", list.join("|"))
        }
        _ => ("none", String::new()),
    }
}

#[test]
fn method_and_url() {
    for (text, method, url) in [
        ("curl http://x", "GET", "http://x"),
        ("$ curl http://x", "GET", "http://x"),
        ("/usr/bin/curl --url http://x", "GET", "http://x"),
        ("curl.exe http://x", "GET", "http://x"),
        ("curl -X put http://x", "PUT", "http://x"),
        ("curl -XDELETE http://x", "DELETE", "http://x"),
        ("curl --request PATCH http://x", "PATCH", "http://x"),
        ("curl -d a=1 http://x", "POST", "http://x"),
        ("curl -F a=1 http://x", "POST", "http://x"),
        ("curl -I http://x", "HEAD", "http://x"),
        ("curl -sSLXPUT http://x", "PUT", "http://x"),
        (
            "curl -sfivg --compressed --location http://x",
            "GET",
            "http://x",
        ),
        ("curl http://x | jq .", "GET", "http://x"),
        ("curl http://x > out.json", "GET", "http://x"),
        ("curl http://x && ls", "GET", "http://x"),
        ("curl {{baseUrl}}/a", "GET", "{{baseUrl}}/a"),
    ] {
        let http = import(text);
        assert_eq!(http.method.as_deref(), Some(method), "{text}");
        assert_eq!(http.url.as_deref(), Some(url), "{text}");
    }
}

#[test]
fn quotes() {
    for (word, value) in [
        ("'a b'", "a b"),
        ("'a\\nb'", "a\\nb"),
        ("'it'\\''s'", "it's"),
        ("\"a \\\"b\\\" \\$c \\\\ \\`d \\e\"", "a \"b\" $c \\ `d \\e"),
        ("\"one\\\ntwo\"", "onetwo"),
        ("a\\ b", "a b"),
        (
            "$'a\\'b\\n\\t\\r\\\\ \\\"c \\x41 \\u00e9 \\101 \\q'",
            "a'b\n\t\r\\ \"c A é A \\q",
        ),
        ("'a\nb'", "a\nb"),
        ("$HOME", "$HOME"),
        ("''", ""),
    ] {
        let http = import(&format!(
            "curl http://x -H 'Content-Type: text/plain' -d {word}"
        ));
        assert_eq!(body(&http), ("text", value.to_string()), "{word}");
    }
}

#[test]
fn more_than_one_line() {
    for end in ["\\\n", "\\\r\n", "\n"] {
        let http = import(&format!("curl {end}  -H 'A: 1' {end}  http://x"));
        assert_eq!(headers(&http), [("A", "1")]);
        assert_eq!(http.url.as_deref(), Some("http://x"));
    }
}

#[test]
fn headers_and_auth() {
    let http = import(
        "curl http://x -H 'A: b: c' --header 'Empty;' -H 'Removed:' -b 'a=1' --cookie b=2 -A agent -e http://r",
    );
    assert_eq!(
        headers(&http),
        [
            ("A", "b: c"),
            ("Empty", ""),
            ("User-Agent", "agent"),
            ("Referer", "http://r"),
            ("Cookie", "a=1; b=2"),
        ]
    );
    for (text, user, password) in [
        ("-u me:p:w", "me", Some("p:w")),
        ("-ume:pw", "me", Some("pw")),
        ("--user me", "me", None),
    ] {
        assert_eq!(
            import(&format!("curl http://x {text}")).auth,
            Some(AuthField::Known(Auth::Basic {
                username: Some(user.into()),
                password: password.map(String::from),
            }))
        );
    }
    assert_eq!(
        import("curl http://x --oauth2-bearer t").auth,
        Some(AuthField::Known(Auth::Bearer {
            token: Some("t".into())
        }))
    );
}

#[test]
fn data_gives_the_body_of_the_content_type() {
    for (text, expected, kept) in [
        ("-d '{\"a\":1}'", ("json", "{\"a\":1}"), None),
        (
            "-H 'content-type: application/json' -d '{}'",
            ("json", "{}"),
            None,
        ),
        ("--json '[1]' ", ("json", "[1]"), None),
        (
            "-H 'Content-Type: application/json' -d '{\"a\":{{id}}}'",
            ("json", "{\"a\":{{id}}}"),
            None,
        ),
        (
            "-H 'Content-Type: application/vnd.api+json' -d '{}'",
            ("json", "{}"),
            Some("application/vnd.api+json"),
        ),
        (
            "-H 'Content-Type: application/json' -d 'a=1'",
            ("text", "a=1"),
            Some("application/json"),
        ),
        ("-d a=1 -d 'b=x%20y+z%26'", ("form", "a=1|b=x y z&"), None),
        ("-d ''", ("form", ""), None),
        (
            "-H 'Content-Type: application/x-www-form-urlencoded' --data-raw 'a=@b'",
            ("form", "a=@b"),
            None,
        ),
        (
            "-d 'plain'",
            ("text", "plain"),
            Some("application/x-www-form-urlencoded"),
        ),
        (
            "-H 'Content-Type: application/x-www-form-urlencoded' -d plain",
            ("text", "plain"),
            Some("application/x-www-form-urlencoded"),
        ),
        (
            "-d 'a=%ff'",
            ("text", "a=%ff"),
            Some("application/x-www-form-urlencoded"),
        ),
        (
            "-d 'a=%4'",
            ("text", "a=%4"),
            Some("application/x-www-form-urlencoded"),
        ),
        (
            "--data-urlencode 'a=1 & 2' --data-urlencode '=b=c' --data-urlencode 'd e'",
            ("text", "a=1%20%26%202&b%3Dc&d%20e"),
            Some("application/x-www-form-urlencoded"),
        ),
        ("--data-urlencode 'a=1 & é'", ("form", "a=1 & é"), None),
        (
            "-H 'Content-Type: application/xml' --data-binary '<a/>'",
            ("xml", "<a/>"),
            None,
        ),
        (
            "-H 'Content-Type: text/xml' -d '<a/>'",
            ("xml", "<a/>"),
            Some("text/xml"),
        ),
        (
            "-H 'Content-Type: text/csv' -d 'a,b'",
            ("text", "a,b"),
            Some("text/csv"),
        ),
    ] {
        let http = import(&format!("curl http://x {text}"));
        let (kind, value) = body(&http);
        assert_eq!((kind, value.as_str()), expected, "{text}");
        let content_type = http
            .headers
            .iter()
            .find(|h| h.name.eq_ignore_ascii_case("content-type"));
        assert_eq!(content_type.map(|h| h.value.as_str()), kept, "{text}");
    }
    let json = import("curl http://x --json '{}'");
    assert_eq!(headers(&json), [("Accept", "application/json")]);
}

#[test]
fn form_parts() {
    let http = import(
        "curl http://x -F a=1 -F 'b=@/tmp/a.png;type=image/png' -F 'c=@\"x;\\\"y.txt\"' --form-string 'd=@no;type=x' -F 'e=v;type=text/csv' -F 'f=\"open'",
    );
    assert_eq!(
        body(&http),
        (
            "multipart",
            "a text 1 -|b file /tmp/a.png image/png|c file x;\"y.txt -|d text @no;type=x -|e text v text/csv|f text open -"
                .to_string()
        )
    );
}

#[test]
fn get_moves_the_data_to_the_query() {
    let http = import("curl -G http://x/p?a=1 -d b=2 --data-urlencode 'c=3 4'");
    assert_eq!(http.method.as_deref(), Some("GET"));
    assert_eq!(http.url.as_deref(), Some("http://x/p?a=1&b=2&c=3%204"));
    assert!(http.body.is_none());
    let params: Vec<_> = http
        .params
        .iter()
        .map(|p| (p.kind, p.name.as_str(), p.value.as_str()))
        .collect();
    assert_eq!(
        params,
        [
            (ParamKind::Query, "a", "1"),
            (ParamKind::Query, "b", "2"),
            (ParamKind::Query, "c", "3%204"),
        ]
    );
    assert_eq!(
        import("curl -G http://x -d b=2").url.as_deref(),
        Some("http://x?b=2")
    );
    let flag = import("curl 'http://x?flag#top'");
    assert_eq!(flag.url.as_deref(), Some("http://x?flag#top"));
    assert!(flag.params.is_empty());
    assert_eq!(import("curl 'http://x?a=1#top'").params[0].value, "1");
}

#[test]
fn ignored_flags_are_listed() {
    let (http, ignored) = from_curl(
        "curl -k -m 10 --max-time 5 -o out --unknown -d @body.json --data-urlencode n@f -H @h -H nocolon -b jar.txt -F 'a=<f' -F 'b=@f;filename=x' -F broken http://x http://y",
    )
    .unwrap();
    assert_eq!(http.url.as_deref(), Some("http://x"));
    assert_eq!(
        ignored,
        [
            "-k",
            "-m",
            "--max-time",
            "-o",
            "--unknown",
            "-d @body.json",
            "--data-urlencode n@f",
            "-H @h",
            "-H nocolon",
            "-b jar.txt",
            "-F a=<f",
            "-F ;filename=x",
            "-F broken",
            "http://y",
        ]
    );
    assert_eq!(body(&http).1, "b file f -");
}

#[test]
fn text_that_is_not_a_command() {
    for (text, message) in [
        ("", "This is not a cURL command."),
        ("wget http://x", "This is not a cURL command."),
        ("curl", "The command has no URL."),
        ("curl 'http://x", "A quote is not closed."),
        ("curl \"http://x", "A quote is not closed."),
        ("curl $'http://x", "A quote is not closed."),
        ("curl http://x -H", "-H needs a value."),
    ] {
        assert_eq!(from_curl(text).unwrap_err(), message, "{text}");
    }
}
