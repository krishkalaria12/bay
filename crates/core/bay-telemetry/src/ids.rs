//! UUIDv7 (RFC 9562) and UTC timestamps. The host supplies entropy and time.
use chrono::{DateTime, Utc};

pub fn uuid(ms: f64, mut random: [u8; 16]) -> String {
    random[..6].copy_from_slice(&(ms as u64).to_be_bytes()[2..]);
    random[6] = 0x70 | (random[6] & 0x0f);
    random[8] = 0x80 | (random[8] & 0x3f);
    let hex = format!("{:032x}", u128::from_be_bytes(random));
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

pub fn valid(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == b'-',
            _ => c.is_ascii_hexdigit(),
        })
}

pub fn utc(ms: f64) -> DateTime<Utc> {
    DateTime::from_timestamp_millis(ms as i64).unwrap_or(DateTime::UNIX_EPOCH)
}

pub fn day(ms: f64) -> String {
    utc(ms).date_naive().to_string()
}

#[cfg(test)]
mod tests {
    #[test]
    fn v7_uses_the_supplied_time_and_entropy() {
        assert_eq!(
            super::uuid(1., [255; 16]),
            "00000000-0001-7fff-bfff-ffffffffffff"
        );
        assert_eq!(super::day(0.), "1970-01-01");
    }
}
