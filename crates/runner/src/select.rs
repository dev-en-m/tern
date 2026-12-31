use collection::RequestFile;

fn calls_test(code: &str) -> bool {
    let mut rest = code;
    let mut before = ' ';
    while let Some(c) = rest.chars().next() {
        let after = &rest[c.len_utf8()..];
        if let Some(comment) = rest.strip_prefix("//") {
            rest = comment.find('\n').map_or("", |end| &comment[end..]);
            continue;
        }
        if let Some(comment) = rest.strip_prefix("/*") {
            rest = comment.split_once("*/").map_or("", |(_, rest)| rest);
            continue;
        }
        if matches!(c, '"' | '\'' | '`') {
            let mut escaped = false;
            let end = after.find(|next| {
                let found = next == c && !escaped;
                escaped = next == '\\' && !escaped;
                found
            });
            rest = end.map_or("", |end| &after[end + 1..]);
            before = c;
            continue;
        }
        let word_before = before.is_alphanumeric() || matches!(before, '_' | '$' | '.');
        let call = rest.strip_prefix("test").map(str::trim_start);
        if !word_before && call.is_some_and(|call| call.starts_with('(')) {
            return true;
        }
        before = c;
        rest = after;
    }
    false
}

pub fn has_tests(file: &RequestFile) -> bool {
    file.runtime.as_ref().is_some_and(|runtime| {
        let mut assertions = runtime.assertions.iter();
        assertions.any(|assertion| assertion.disabled != Some(true))
            || runtime.scripts.iter().any(|s| calls_test(&s.code))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calls_of_test_are_found() {
        for (code, expected) in [
            ("test('a', () => {})", true),
            ("const a = 'x\\'';\ntest ('a')", true),
            ("/* a */ test(1) // b", true),
            ("// test(1)\nlet a", false),
            ("// test(1)", false),
            ("/* test(1) */ 1", false),
            ("/* test(1)", false),
            ("\"test(1)\" + `test(1)`", false),
            ("'test(1)", false),
            ("re.test(1); mytest(1); testing(1); test", false),
            ("", false),
        ] {
            assert_eq!(calls_test(code), expected, "{code}");
        }
    }

    #[test]
    fn requests_with_checks_are_found() {
        for (runtime, expected) in [
            ("assertions: [{expression: a}]", true),
            ("assertions: [{expression: a, disabled: true}]", false),
            ("scripts: [{type: tests, code: test(1)}]", true),
            ("scripts: [{type: tests, code: a}]", false),
        ] {
            let folder = tempfile::tempdir().unwrap();
            let path = folder.path().join("a.yml");
            std::fs::write(&path, format!("runtime:\n  {runtime}\n")).unwrap();
            let file = collection::load_request(&path).unwrap();
            assert_eq!(has_tests(&file), expected, "{runtime}");
        }
        assert!(!has_tests(&RequestFile::default()));
    }
}
