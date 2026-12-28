use std::collections::HashMap;
use std::sync::LazyLock;
use std::time::{SystemTime, UNIX_EPOCH};

const ALPHANUMERIC: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
const NANO: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789_-";
const MIXED: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";

fn pick(alphabet: &[u8], length: usize) -> String {
    (0..length)
        .map(|_| alphabet[fastrand::usize(..alphabet.len())] as char)
        .collect()
}

fn hex(bytes: usize) -> String {
    (0..bytes)
        .map(|_| format!("{:02x}", fastrand::u8(..)))
        .collect()
}

fn joined(parts: usize, separator: &str, part: impl Fn() -> String) -> String {
    (0..parts)
        .map(|_| part())
        .collect::<Vec<_>>()
        .join(separator)
}

pub(crate) fn uuid() -> String {
    let mut bytes: [u8; 16] = std::array::from_fn(|_| fastrand::u8(..));
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let text: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &text[..8],
        &text[8..12],
        &text[12..16],
        &text[16..20],
        &text[20..]
    )
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn coordinate(limit: f64) -> String {
    format!("{:.4}", fastrand::f64() * 2.0 * limit - limit)
}

pub fn iso_timestamp(ms: u64) -> String {
    let days = (ms / 86_400_000) as i64;
    let rest = ms % 86_400_000;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        rest / 3_600_000,
        rest / 60_000 % 60,
        rest / 1000 % 60,
        rest % 1000
    )
}

static FAKER: LazyLock<HashMap<String, Vec<String>>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../vendor/faker.json")).expect("the word lists are valid")
});

fn part(key: &str) -> Option<String> {
    if let Some(patterns) = FAKER.get(key) {
        return Some(expand(&patterns[fastrand::usize(..patterns.len())]));
    }
    if let Some((low, high)) = key.split_once('-') {
        let (low, high): (u32, u32) = (low.parse().ok()?, high.parse().ok()?);
        return Some(fastrand::u32(low..=high).to_string());
    }
    if let Some(word) = FAKER.get(&key.to_lowercase()) {
        let word = &word[fastrand::usize(..word.len())];
        return Some(word[..1].to_uppercase() + &word[1..]);
    }
    let alphabet: &[u8] = match key.get(..1)? {
        "#" => b"0123456789",
        "A" => b"ABCDEFGHIJKLMNOPQRSTUVWXYZ",
        "b" => b"023456789acdefghjklmnpqrstuvwxyz",
        _ => return None,
    };
    Some(pick(alphabet, key[1..].parse().ok()?))
}

fn expand(pattern: &str) -> String {
    let mut out = String::new();
    let mut rest = pattern;
    while let Some((before, (key, after))) = rest
        .split_once('{')
        .and_then(|(before, rest)| Some((before, rest.split_once('}')?)))
    {
        out.push_str(before);
        out.push_str(&part(key).unwrap_or_default());
        rest = after;
    }
    out + rest
}

fn iban() -> String {
    let account = pick(b"0123456789", 18);
    let number: u128 = format!("{account}131400").parse().unwrap_or_default();
    format!("DE{:02}{account}", 98 - number % 97)
}

const DAY: u64 = 86_400_000;

pub fn value(name: &str) -> Option<String> {
    Some(match name {
        "$guid" | "$randomUUID" => uuid(),
        "$timestamp" => (now_ms() / 1000).to_string(),
        "$isoTimestamp" => iso_timestamp(now_ms()),
        "$randomInt" => fastrand::u32(0..=1000).to_string(),
        "$randomBoolean" => fastrand::bool().to_string(),
        "$randomAlphaNumeric" => pick(ALPHANUMERIC, 1),
        "$randomNanoId" => pick(NANO, 21),
        "$randomHexColor" => format!("#{}", hex(3)),
        "$randomIP" | "$randomIPV4" => joined(4, ".", || fastrand::u8(..).to_string()),
        "$randomIPV6" => joined(8, ":", || hex(2)),
        "$randomMACAddress" => joined(6, ":", || hex(1)),
        "$randomSemver" => joined(3, ".", || fastrand::u8(0..10).to_string()),
        "$randomLatitude" => coordinate(90.0),
        "$randomLongitude" => coordinate(180.0),
        "$randomPassword" => pick(MIXED, 15),
        "$randomBankAccount" => pick(b"0123456789", 8),
        "$randomPrice" => format!("{}.{:02}", fastrand::u32(0..1000), fastrand::u8(0..100)),
        "$randomBankAccountIban" => iban(),
        "$randomCreditCardMask" => {
            let iban = iban();
            format!("{}{}{}", &iban[..4], "*".repeat(16), &iban[20..])
        }
        "$randomDateFuture" => iso_timestamp(now_ms() + fastrand::u64(DAY..365 * DAY)),
        "$randomDatePast" => iso_timestamp(now_ms() - fastrand::u64(DAY..365 * DAY)),
        "$randomDateRecent" => iso_timestamp(now_ms() - fastrand::u64(1..DAY)),
        _ => return part(name.strip_prefix('$').filter(|n| n.starts_with("random"))?),
    })
}
