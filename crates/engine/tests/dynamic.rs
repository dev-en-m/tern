use collection::HttpDetails;
use engine::{Variables, interpolate, missing_variables};

fn url(text: &str) -> HttpDetails {
    HttpDetails {
        url: Some(text.into()),
        ..Default::default()
    }
}

fn value(name: &str) -> String {
    interpolate(&url(&format!("{{{{{name}}}}}")), &Variables::new())
        .url
        .unwrap()
}

fn all(text: &str, allowed: impl Fn(char) -> bool) -> bool {
    !text.is_empty() && text.chars().all(allowed)
}

fn hex(c: char) -> bool {
    c.is_ascii_hexdigit() && !c.is_ascii_uppercase()
}

#[test]
fn dynamic_variables_have_the_right_format() {
    for name in ["$guid", "$randomUUID"] {
        let id = value(name);
        let parts: Vec<&str> = id.split('-').collect();
        assert_eq!(
            parts.iter().map(|p| p.len()).collect::<Vec<_>>(),
            [8, 4, 4, 4, 12],
            "{id}"
        );
        assert!(all(&id.replace('-', ""), hex), "{id}");
        assert!(parts[2].starts_with('4'), "{id}");
        assert!(matches!(&parts[3][..1], "8" | "9" | "a" | "b"), "{id}");
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let stamp: u64 = value("$timestamp").parse().unwrap();
    assert!(stamp.abs_diff(now) < 5);
    let iso = value("$isoTimestamp");
    assert_eq!(iso.len(), 24, "{iso}");
    assert!(
        iso.ends_with('Z') && &iso[4..5] == "-" && &iso[10..11] == "T",
        "{iso}"
    );
    assert!(iso[..4].parse::<u32>().unwrap() >= 2026, "{iso}");
    let int: u32 = value("$randomInt").parse().unwrap();
    assert!(int <= 1000);
    assert!(matches!(value("$randomBoolean").as_str(), "true" | "false"));
    let one = value("$randomAlphaNumeric");
    assert!(one.len() == 1 && all(&one, |c| c.is_ascii_lowercase() || c.is_ascii_digit()));
    let nano = value("$randomNanoId");
    assert!(nano.len() == 21 && all(&nano, |c| c.is_ascii_alphanumeric() || c == '_' || c == '-'));
    let color = value("$randomHexColor");
    assert!(
        color.len() == 7 && color.starts_with('#') && all(&color[1..], hex),
        "{color}"
    );
    for name in ["$randomIP", "$randomIPV4"] {
        let ip = value(name);
        assert!(ip.parse::<std::net::Ipv4Addr>().is_ok(), "{ip}");
    }
    let ip6 = value("$randomIPV6");
    assert!(
        ip6.parse::<std::net::Ipv6Addr>().is_ok() && ip6.split(':').count() == 8,
        "{ip6}"
    );
    let mac = value("$randomMACAddress");
    assert!(
        mac.len() == 17 && mac.split(':').all(|p| p.len() == 2 && all(p, hex)),
        "{mac}"
    );
    let semver = value("$randomSemver");
    assert!(semver.split('.').all(|p| p.parse::<u32>().is_ok()) && semver.split('.').count() == 3);
    let latitude: f64 = value("$randomLatitude").parse().unwrap();
    assert!((-90.0..=90.0).contains(&latitude));
    let longitude: f64 = value("$randomLongitude").parse().unwrap();
    assert!((-180.0..=180.0).contains(&longitude));
    let password = value("$randomPassword");
    assert!(password.len() == 15 && all(&password, |c| c.is_ascii_alphanumeric()));
    let account = value("$randomBankAccount");
    assert!(account.len() == 8 && all(&account, |c| c.is_ascii_digit()));
    let price = value("$randomPrice");
    let (whole, cents) = price.split_once('.').unwrap();
    assert!(
        whole.parse::<u32>().unwrap() <= 1000 && cents.len() == 2,
        "{price}"
    );
}

#[test]
fn each_use_gives_a_new_value() {
    let both = interpolate(&url("{{$guid}} {{$guid}}"), &Variables::new())
        .url
        .unwrap();
    let (a, b) = both.split_once(' ').unwrap();
    assert_ne!(a, b);
}

#[test]
fn unsupported_dynamic_variable_is_missing() {
    let http = url("{{$randomNothing}} {{$guid}}");
    assert!(
        interpolate(&http, &Variables::new())
            .url
            .unwrap()
            .starts_with("{{$randomNothing}} ")
    );
    assert_eq!(
        missing_variables(&http, &Variables::new()),
        ["$randomNothing"]
    );
}

#[test]
fn process_env_both_notations() {
    let variables = Variables::from([("process.env.TOKEN".to_string(), "t".to_string())]);
    let http = url(
        "{{process.env.TOKEN}} {{process.env['TOKEN']}} {{process.env[\"TOKEN\"]}} {{process.env.NONE}}",
    );
    assert_eq!(
        interpolate(&http, &variables).url.unwrap(),
        "t t t {{process.env.NONE}}"
    );
    assert_eq!(missing_variables(&http, &variables), ["process.env.NONE"]);
}

#[test]
fn iso_dates_are_correct() {
    assert_eq!(engine::iso_timestamp(0), "1970-01-01T00:00:00.000Z");
    assert_eq!(
        engine::iso_timestamp(951_782_400_123),
        "2000-02-29T00:00:00.123Z"
    );
    assert_eq!(
        engine::iso_timestamp(1_798_675_200_000),
        "2026-12-31T00:00:00.000Z"
    );
}

const BRUNO: &str = "guid timestamp isoTimestamp randomUUID randomNanoId randomAlphaNumeric randomBoolean randomInt randomColor randomHexColor randomAbbreviation randomIP randomIPV4 randomIPV6 randomMACAddress randomPassword randomLocale randomUserAgent randomProtocol randomSemver randomFirstName randomLastName randomFullName randomNamePrefix randomNameSuffix randomJobArea randomJobDescriptor randomJobTitle randomJobType randomPhoneNumber randomPhoneNumberExt randomCity randomStreetName randomStreetAddress randomCountry randomCountryCode randomLatitude randomLongitude randomAvatarImage randomImageUrl randomAbstractImage randomAnimalsImage randomBusinessImage randomCatsImage randomCityImage randomFoodImage randomNightlifeImage randomFashionImage randomPeopleImage randomNatureImage randomSportsImage randomTransportImage randomImageDataUri randomBankAccount randomBankAccountName randomCreditCardMask randomBankAccountBic randomBankAccountIban randomTransactionType randomCurrencyCode randomCurrencyName randomCurrencySymbol randomBitcoin randomCompanyName randomCompanySuffix randomBs randomBsAdjective randomBsBuzz randomBsNoun randomCatchPhrase randomCatchPhraseAdjective randomCatchPhraseDescriptor randomCatchPhraseNoun randomDatabaseColumn randomDatabaseType randomDatabaseCollation randomDatabaseEngine randomDateFuture randomDatePast randomDateRecent randomWeekday randomMonth randomDomainName randomDomainSuffix randomDomainWord randomEmail randomExampleEmail randomUserName randomUrl randomFileName randomFileType randomFileExt randomCommonFileName randomCommonFileType randomCommonFileExt randomFilePath randomDirectoryPath randomMimeType randomPrice randomProduct randomProductAdjective randomProductMaterial randomProductName randomDepartment randomNoun randomVerb randomIngverb randomAdjective randomWord randomWords randomPhrase randomLoremWord randomLoremWords randomLoremSentence randomLoremSentences randomLoremParagraph randomLoremParagraphs randomLoremText randomLoremSlug randomLoremLines";

#[test]
fn all_dynamic_variables_of_bruno_have_a_value() {
    for name in BRUNO.split(' ') {
        for _ in 0..50 {
            let text = value(&format!("${name}"));
            assert!(
                !text.is_empty() && !text.contains(['{', '}']),
                "{name}: {text}"
            );
        }
    }
    let http = url("{{$randomNothing}}");
    assert_eq!(
        missing_variables(&http, &Variables::new()),
        ["$randomNothing"]
    );
}

#[test]
fn data_set_variables_have_the_right_format() {
    for _ in 0..200 {
        let email = value("$randomExampleEmail");
        let (user, host) = email.split_once('@').unwrap();
        assert!(!user.is_empty() && host.starts_with("example."), "{email}");
        let iban = value("$randomBankAccountIban");
        let digits: u128 = format!("{}1314{}", &iban[4..], &iban[2..4])
            .parse()
            .unwrap();
        assert!(
            iban.starts_with("DE") && iban.len() == 22 && digits % 97 == 1,
            "{iban}"
        );
        let mask = value("$randomCreditCardMask");
        assert!(
            mask.len() == 22 && mask[4..20].chars().all(|c| c == '*'),
            "{mask}"
        );
        let phone = value("$randomPhoneNumberExt");
        assert!(
            phone.len() == 19 && phone[14..].starts_with(" x"),
            "{phone}"
        );
        let sentence = value("$randomLoremSentence");
        assert!(
            sentence.starts_with(|c: char| c.is_ascii_uppercase()),
            "{sentence}"
        );
        let now = value("$isoTimestamp");
        assert!(value("$randomDatePast") <= now);
        assert!(value("$randomDateRecent") <= now);
        assert!(value("$randomDateFuture") >= now);
    }
}

#[test]
fn generated_text_is_escaped_in_a_json_body() {
    let http: HttpDetails = serde_saphyr::from_str(
        "body: {type: json, data: '{\"a\": \"{{$randomLoremParagraphs}}\", \"b\": {{raw}}}'}\n",
    )
    .unwrap();
    let variables = Variables::from([("raw".to_string(), "[\"x\"]".to_string())]);
    let Some(collection::BodyField::Known(collection::Body::Json { data })) =
        interpolate(&http, &variables).body
    else {
        panic!("not a JSON body");
    };
    let json: serde_json::Value = serde_json::from_str(&data).unwrap();
    assert_eq!(json["a"].as_str().unwrap().lines().count(), 3);
    assert_eq!(json["b"][0], "x");
}
