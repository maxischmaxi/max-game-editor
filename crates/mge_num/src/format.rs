use std::fmt;
use std::str::FromStr;
use std::sync::LazyLock;

use serde::{Deserialize, Serialize};

use crate::Big;

/// How large numbers are written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "reflect", derive(bevy_reflect::Reflect))]
pub enum Notation {
    /// `1.23 M`, `4.56 Qa` and so on, scientific above the last suffix.
    #[default]
    Mixed,
    /// `1.23e6`
    Scientific,
    /// Exponents in steps of three: `12.3e6`
    Engineering,
    /// Suffixes from letters: `1.23 aa`, `1.23 ab` and so on.
    Letters,
}

/// How a number is written.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[cfg_attr(feature = "reflect", derive(bevy_reflect::Reflect))]
pub struct Format {
    pub notation: Notation,
    /// Digits behind the point. Further ones are cut, never rounded up, so a
    /// price does not look affordable before it is.
    pub decimals: u8,
    /// Smaller numbers are written out as they are.
    pub plain_below: f64,
    /// Leaves zeros at the end away: `1.5 M` instead of `1.50 M`.
    pub trim: bool,
}

impl Default for Format {
    fn default() -> Self {
        Self {
            notation: Notation::Mixed,
            decimals: 2,
            plain_below: 1000.0,
            trim: true,
        }
    }
}

/// Suffixes of the first thousands.
pub const SUFFIXES: [&str; 11] = ["K", "M", "B", "T", "Qa", "Qi", "Sx", "Sp", "Oc", "No", "Dc"];
/// What the ones of a larger name start with.
pub const UNITS: [&str; 10] = ["", "U", "D", "T", "Qa", "Qi", "Sx", "Sp", "Oc", "No"];
/// What the tens of a larger name end with.
pub const TENS: [&str; 10] = ["", "Dc", "Vg", "Tg", "Qd", "Qq", "Sg", "St", "Og", "Ng"];
/// The last group of thousands with a suffix, 1e303.
pub const LAST_GROUP: u32 = 101;

/// Numbers written out in full have no more digits than this.
const PLAIN_DIGITS: i64 = 21;

/// The suffix of a group of thousands: 1 is `K`, 2 is `M`, 12 is `UDc`.
/// Nothing for group 0 and beyond [`LAST_GROUP`].
pub fn suffix(group: u32) -> Option<String> {
    match group {
        0 => None,
        1..=11 => Some(SUFFIXES[group as usize - 1].to_owned()),
        12..=100 => {
            let name = group as usize - 1;
            Some(format!("{}{}", UNITS[name % 10], TENS[name / 10]))
        }
        LAST_GROUP => Some("Ce".to_owned()),
        _ => None,
    }
}

/// Every suffix, the one of group 1 first.
static ALL: LazyLock<Vec<String>> = LazyLock::new(|| (1..=LAST_GROUP).filter_map(suffix).collect());

/// The suffix of the letter notation: `aa`, `ab` … `zz`, `aaa` …
fn letters(group: i64) -> Option<String> {
    let letter = |index: i64| (b'a' + index as u8) as char;
    let index = group - 1;
    match index {
        0..676 => Some([letter(index / 26), letter(index % 26)].iter().collect()),
        676..18252 => {
            let index = index - 676;
            let all = [
                letter(index / 676),
                letter(index / 26 % 26),
                letter(index % 26),
            ];
            Some(all.iter().collect())
        }
        _ => None,
    }
}

impl Big {
    /// The number as text.
    pub fn format(self, format: &Format) -> String {
        if self.is_zero() {
            return "0".to_owned();
        }
        // fifteen digits, the noise of the arithmetic behind them is rounded away
        let text = format!("{:.14e}", self.mantissa().abs());
        let (digits, carry) = text.split_once('e').unwrap_or((&text, "0"));
        let digits: String = digits.chars().filter(char::is_ascii_digit).collect();
        let exponent = self.exponent().saturating_add(carry.parse().unwrap_or(0));
        let (decimals, trim) = (format.decimals as usize, format.trim);

        let plain = self.abs() < Big::from(format.plain_below) && exponent < PLAIN_DIGITS;
        let group = exponent.div_euclid(3);
        let lead = exponent.rem_euclid(3) + 1;
        let scientific = || format!("{}e{exponent}", place(&digits, 1, decimals, trim));
        let body = if plain || (0..3).contains(&exponent) {
            place(&digits, exponent + 1, decimals, true)
        } else {
            match format.notation {
                Notation::Scientific => scientific(),
                Notation::Engineering => {
                    let number = place(&digits, lead, decimals, trim);
                    format!("{number}e{}", exponent - (lead - 1))
                }
                Notation::Mixed => match u32::try_from(group).ok().and_then(suffix) {
                    Some(suffix) => format!("{} {suffix}", place(&digits, lead, decimals, trim)),
                    None => scientific(),
                },
                Notation::Letters => match letters(group) {
                    Some(suffix) => format!("{} {suffix}", place(&digits, lead, decimals, trim)),
                    None => scientific(),
                },
            }
        };
        if self.is_negative() && body != "0" {
            format!("-{body}")
        } else {
            body
        }
    }

    /// The number the usual way: `12`, `1.5 K`, `2.25 M`.
    pub fn short(self) -> String {
        self.format(&Format::default())
    }
}

/// Sets the point behind the first `lead` of the digits and cuts what is
/// behind it down to `decimals`.
fn place(digits: &str, lead: i64, decimals: usize, trim: bool) -> String {
    let (whole, mut rest) = if lead <= 0 {
        // only `decimals` of them are kept, a tiny number has endless ones
        let zeros = "0".repeat(lead.unsigned_abs().min(decimals as u64 + 1) as usize);
        ("0".to_owned(), format!("{zeros}{digits}"))
    } else if lead as usize >= digits.len() {
        let zeros = "0".repeat(lead as usize - digits.len());
        (format!("{digits}{zeros}"), String::new())
    } else {
        let (whole, rest) = digits.split_at(lead as usize);
        (whole.to_owned(), rest.to_owned())
    };
    rest.truncate(decimals);
    if trim {
        rest.truncate(rest.trim_end_matches('0').len());
    } else {
        while rest.len() < decimals {
            rest.push('0');
        }
    }
    if rest.is_empty() {
        whole
    } else {
        format!("{whole}.{rest}")
    }
}

impl fmt::Display for Big {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.short())
    }
}

/// The text is no number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParseBigError;

impl fmt::Display for ParseBigError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("not a number")
    }
}

impl std::error::Error for ParseBigError {}

/// Reads `1500`, `0.5`, `1.5e308`, `2E-4`, `1.5M` and `1.5 Qa`. The suffixes
/// are the ones of [`Notation::Mixed`], upper and lower case matter.
impl FromStr for Big {
    type Err = ParseBigError;

    fn from_str(text: &str) -> Result<Big, ParseBigError> {
        let text = text.trim();
        // the longest suffix that fits, `UDc` also ends with `Dc`
        let found = (ALL.iter().enumerate())
            .filter(|(_, suffix)| text.ends_with(suffix.as_str()))
            .max_by_key(|(_, suffix)| suffix.len());
        let (number, group) = match found {
            Some((index, suffix)) => (&text[..text.len() - suffix.len()], index as i64 + 1),
            None => (text, 0),
        };
        let number = number.trim_end();
        let (mantissa, exponent) = match number.split_once(['e', 'E']) {
            // a suffix on top of an exponent is not written by anything
            Some(_) if group > 0 => return Err(ParseBigError),
            Some((mantissa, exponent)) => {
                let digits = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
                if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
                    return Err(ParseBigError);
                }
                // more digits than fit are an exponent beyond every limit
                (mantissa, exponent.parse::<i64>().ok())
            }
            None => (number, Some(0)),
        };
        let plain = |byte: u8| byte.is_ascii_digit() || matches!(byte, b'.' | b'+' | b'-');
        if !mantissa.bytes().any(|byte| byte.is_ascii_digit()) || !mantissa.bytes().all(plain) {
            return Err(ParseBigError);
        }
        let mantissa: f64 = mantissa.parse().map_err(|_| ParseBigError)?;
        // more digits than fit are an exponent beyond every limit
        let Some(exponent) = exponent else {
            let tiny = number.contains("e-") || number.contains("E-");
            let limit = if tiny { 0.0 } else { f64::INFINITY };
            return Ok(Big::from(mantissa * limit));
        };
        Ok(Big::new(mantissa, 0) * Big::new(1.0, exponent) * Big::new(1.0, group * 3))
    }
}

/// A time span in its two largest units: `45s`, `3m 20s`, `5h 12m`, `2d 4h`.
pub fn duration(seconds: f64) -> String {
    // negative and NaN become zero
    let seconds = seconds.max(0.0) as u64;
    let (days, hours) = (seconds / 86_400, seconds / 3600 % 24);
    let (minutes, rest) = (seconds / 60 % 60, seconds % 60);
    let (large, small) = if days > 0 {
        (format!("{days}d"), (hours, "h"))
    } else if hours > 0 {
        (format!("{hours}h"), (minutes, "m"))
    } else if minutes > 0 {
        (format!("{minutes}m"), (rest, "s"))
    } else {
        return format!("{rest}s");
    };
    match small {
        (0, _) => large,
        (count, unit) => format!("{large} {count}{unit}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn short(value: f64) -> String {
        Big::from(value).short()
    }

    #[test]
    fn a_tiny_number_is_zero_without_a_mountain_of_zeros() {
        assert_eq!(Big::new(1.0, i64::MIN / 2).short(), "0");
        assert_eq!(Big::from(0.5).pow(1e15).short(), "0");
    }

    #[test]
    fn small_numbers_are_plain() {
        assert_eq!(short(0.0), "0");
        assert_eq!(short(12.0), "12");
        assert_eq!(short(0.5), "0.5");
        assert_eq!(short(12.25), "12.25");
        assert_eq!(short(999.0), "999");
        assert_eq!(short(999.999), "999.99");
        assert_eq!(short(-3.14559), "-3.14");
        assert_eq!(short(0.29), "0.29");
        assert_eq!(short(0.001), "0");
        assert_eq!(short(-0.001), "0");
        let wide = Format {
            plain_below: 1e9,
            ..Default::default()
        };
        assert_eq!(Big::from(1_234_567.891).format(&wide), "1234567.89");
        assert_eq!(Big::from(1e9).format(&wide), "1 B");
    }

    #[test]
    fn thousands_get_a_k() {
        assert_eq!(short(1000.0), "1 K");
        assert_eq!(short(1500.0), "1.5 K");
        assert_eq!(short(12_340.0), "12.34 K");
        assert_eq!(short(-250_000.0), "-250 K");
        let fixed = Format {
            trim: false,
            ..Default::default()
        };
        assert_eq!(Big::from(1500.0).format(&fixed), "1.50 K");
        assert_eq!(Big::from(1e6).format(&fixed), "1.00 M");
    }

    #[test]
    fn suffixes_follow_the_table() {
        for (exponent, suffix) in [
            (6, "M"),
            (9, "B"),
            (12, "T"),
            (15, "Qa"),
            (33, "Dc"),
            (36, "UDc"),
            (63, "Vg"),
            (93, "Tg"),
            (300, "NoNg"),
            (303, "Ce"),
        ] {
            assert_eq!(Big::new(1.0, exponent).short(), format!("1 {suffix}"));
            assert_eq!(Big::new(2.5, exponent + 1).short(), format!("25 {suffix}"));
        }
        assert_eq!(suffix(0), None);
        assert_eq!(suffix(1).as_deref(), Some("K"));
        assert_eq!(suffix(102), None);
        // no suffix is there twice
        let mut all = ALL.clone();
        all.sort();
        all.dedup();
        assert_eq!(all.len(), LAST_GROUP as usize);
    }

    #[test]
    fn mantissa_is_truncated() {
        assert_eq!(short(999_999.0), "999.99 K");
        assert_eq!(short(1_999_999.0), "1.99 M");
        // the noise of an f64 is no reason to show less
        assert_eq!((Big::from(1.15) * Big::from(1e8)).short(), "115 M");
        assert_eq!((Big::from(0.1) + Big::from(0.2)).short(), "0.3");
    }

    #[test]
    fn beyond_the_table_is_scientific() {
        assert_eq!(Big::new(1.0, 306).short(), "1e306");
        assert_eq!((Big::from(1.5e300) * Big::from(1e300)).short(), "1.5e600");
        assert_eq!(Big::new(-9.999, 100_000).short(), "-9.99e100000");
        let scientific = Format {
            notation: Notation::Scientific,
            plain_below: 0.0,
            ..Default::default()
        };
        assert_eq!(Big::from(1_234_000.0).format(&scientific), "1.23e6");
        assert_eq!(Big::new(2.0, -5).format(&scientific), "2e-5");
        assert_eq!(Big::new(2.0, -50).format(&scientific), "2e-50");
        assert_eq!(Big::new(2.0, -50).short(), "0");
    }

    #[test]
    fn other_notations() {
        let engineering = Format {
            notation: Notation::Engineering,
            ..Default::default()
        };
        assert_eq!(Big::from(12_300_000.0).format(&engineering), "12.3e6");
        assert_eq!(Big::new(1.0, 600).format(&engineering), "1e600");
        let letters = Format {
            notation: Notation::Letters,
            ..Default::default()
        };
        assert_eq!(Big::from(1230.0).format(&letters), "1.23 aa");
        assert_eq!(Big::from(1.5e6).format(&letters), "1.5 ab");
        assert_eq!(Big::new(1.0, 78).format(&letters), "1 az");
        assert_eq!(Big::new(1.0, 81).format(&letters), "1 ba");
        assert_eq!(Big::new(1.0, 676 * 3).format(&letters), "1 zz");
        assert_eq!(Big::new(1.0, 677 * 3).format(&letters), "1 aaa");
    }

    #[test]
    fn parse_reads_what_format_wrote() {
        let numbers = [
            Big::ZERO,
            Big::from(0.5),
            Big::from(12.25),
            Big::from(-999.0),
            Big::from(1500.0),
            Big::from(999_999.0),
            Big::from(-4.56e16),
            Big::new(7.77, 36),
            Big::new(1.0, 303),
            Big::new(3.21, 5000),
        ];
        for number in numbers {
            let read: Big = number.short().parse().unwrap();
            assert!(
                read.approx_eq(number, 1e-2),
                "{number:?} as {}",
                number.short()
            );
            // stored it comes back as it was
            assert_eq!(number.exact().parse::<Big>().unwrap(), number);
        }
        for (text, wanted) in [
            ("1500", Big::from(1500.0)),
            ("1.5M", Big::from(1.5e6)),
            (" 1.5 Qa ", Big::from(1.5e15)),
            ("2E-4", Big::from(2e-4)),
            ("1e1000", Big::new(1.0, 1000)),
            ("+3", Big::from(3.0)),
            ("-.5", Big::from(-0.5)),
            ("1e99999999999999999999999", Big::MAX),
            ("1e-99999999999999999999999", Big::ZERO),
        ] {
            let read: Big = text.parse().unwrap();
            assert!(read.approx_eq(wanted, 1e-12), "{text}");
        }
    }

    #[test]
    fn parse_rejects_garbage() {
        for text in [
            "", " ", "many", "1.5 m", "1.5 Zz", "K", "e5", "1e", "1e5.5", "1.2.3", "inf", "NaN",
            "1e5 K", "0x10", "1 2",
        ] {
            assert_eq!(text.parse::<Big>(), Err(ParseBigError), "{text:?}");
        }
    }

    #[test]
    fn durations_use_two_units() {
        assert_eq!(duration(0.0), "0s");
        assert_eq!(duration(45.9), "45s");
        assert_eq!(duration(200.0), "3m 20s");
        assert_eq!(duration(180.0), "3m");
        assert_eq!(duration(5.0 * 3600.0 + 12.0 * 60.0 + 59.0), "5h 12m");
        assert_eq!(duration(2.0 * 86_400.0 + 4.0 * 3600.0 + 100.0), "2d 4h");
        assert_eq!(duration(-5.0), "0s");
        assert_eq!(duration(f64::NAN), "0s");
    }
}
