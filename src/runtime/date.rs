use chrono::{Datelike, Local, NaiveDate};

use crate::Error;

const DATE_OVERRIDE: &str = "HERITAGE_CLIPPER_TODAY";
const EPOCH: u16 = 1900;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Date(Option<NaiveDate>);

impl Date {
    pub(super) fn from_parts(year: u16, month: u16, day: u16) -> Option<Self> {
        if !(1..=9999).contains(&year) {
            return None;
        }
        NaiveDate::from_ymd_opt(year.into(), month.into(), day.into()).map(|date| Self(Some(date)))
    }

    pub(super) fn from_dbf(bytes: &[u8]) -> Option<Self> {
        if matches!(bytes, b"" | b"        " | b"00000000") {
            return Some(Self::default());
        }
        let bytes: &[u8; 8] = bytes.try_into().ok()?;
        Self::from_parts(
            digits(&bytes[..4])?,
            digits(&bytes[4..6])?,
            digits(&bytes[6..])?,
        )
    }

    pub(super) fn dbf(self) -> [u8; 8] {
        let Some(date) = self.0 else {
            return *b"        ";
        };
        let mut bytes = *b"00000000";
        write_digits(&mut bytes[..4], date.year() as u32);
        write_digits(&mut bytes[4..6], date.month());
        write_digits(&mut bytes[6..], date.day());
        bytes
    }

    pub(super) fn today(line: usize) -> Result<Self, Error> {
        match std::env::var(DATE_OVERRIDE) {
            Ok(value) => Self::from_dbf(value.as_bytes())
                .filter(|date| !date.is_empty())
                .ok_or_else(|| {
                    Error::new(
                        line,
                        format!("{DATE_OVERRIDE} requires a valid YYYYMMDD date"),
                    )
                }),
            Err(std::env::VarError::NotPresent) => Ok(Self(Some(Local::now().date_naive()))),
            Err(std::env::VarError::NotUnicode(_)) => Err(Error::new(
                line,
                format!("{DATE_OVERRIDE} requires an ASCII date"),
            )),
        }
    }

    pub(super) fn is_empty(self) -> bool {
        self.0.is_none()
    }

    pub(super) fn part(self, name: &str) -> i64 {
        self.0.map_or(0, |date| match name {
            "YEAR" => i64::from(date.year()),
            "MONTH" => i64::from(date.month()),
            "DAY" => i64::from(date.day()),
            "DOW" => i64::from(date.weekday().number_from_sunday()),
            _ => unreachable!("expected date component function"),
        })
    }

    fn ordinal(self) -> i64 {
        self.0.map_or(0, |date| i64::from(date.num_days_from_ce()))
    }

    pub(super) fn offset(self, days: i64, subtract: bool) -> Option<Self> {
        if self.is_empty() {
            return Some(self);
        }
        let ordinal = if subtract {
            self.ordinal().checked_sub(days)?
        } else {
            self.ordinal().checked_add(days)?
        };
        let date = NaiveDate::from_num_days_from_ce_opt(ordinal.try_into().ok()?)?;
        (1..=9999)
            .contains(&date.year())
            .then_some(Self(Some(date)))
    }

    pub(super) fn difference(self, other: Self) -> i64 {
        self.ordinal() - other.ordinal()
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) enum DateFormat {
    #[default]
    American,
    British,
    French,
    German,
    Italian,
    Ansi,
    Japan,
    Usa,
}

impl DateFormat {
    pub(crate) fn named(name: &str) -> Option<Self> {
        Some(match name {
            "AMERICAN" => Self::American,
            "BRITISH" => Self::British,
            "FRENCH" => Self::French,
            "GERMAN" => Self::German,
            "ITALIAN" => Self::Italian,
            "ANSI" => Self::Ansi,
            "JAPAN" => Self::Japan,
            "USA" => Self::Usa,
            _ => return None,
        })
    }

    fn layout(self) -> ([usize; 3], u8) {
        // Indices into [year, month, day].
        match self {
            Self::American => ([1, 2, 0], b'/'),
            Self::British | Self::French => ([2, 1, 0], b'/'),
            Self::German => ([2, 1, 0], b'.'),
            Self::Italian => ([2, 1, 0], b'-'),
            Self::Ansi => ([0, 1, 2], b'.'),
            Self::Japan => ([0, 1, 2], b'/'),
            Self::Usa => ([1, 2, 0], b'-'),
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct DateSettings {
    pub format: DateFormat,
    pub century: bool,
}

impl DateSettings {
    pub fn british(self) -> Self {
        Self {
            format: DateFormat::British,
            ..self
        }
    }

    pub fn layout(self) -> ([usize; 3], u8) {
        self.format.layout()
    }

    pub fn mask(self) -> Vec<u8> {
        let (order, separator) = self.layout();
        let mut mask = Vec::with_capacity(10);
        for (index, part) in order.into_iter().enumerate() {
            if index > 0 {
                mask.push(separator);
            }
            mask.extend_from_slice(if part == 0 && self.century {
                b"9999"
            } else {
                b"99"
            });
        }
        mask
    }

    pub fn format(self, date: Date) -> Vec<u8> {
        let mut formatted = self.mask();
        let (order, _) = self.layout();
        let stored = date.dbf();
        let parts = [
            &stored[if self.century { 0 } else { 2 }..4],
            &stored[4..6],
            &stored[6..8],
        ];
        let mut at = 0;
        for part in order {
            let bytes = parts[part];
            formatted[at..at + bytes.len()].copy_from_slice(bytes);
            at += bytes.len() + 1;
        }
        formatted
    }

    pub fn parse(self, input: &[u8]) -> Option<Date> {
        let input = input.trim_ascii();
        if input.is_empty() {
            return Some(Date::default());
        }
        let (order, _) = self.layout();
        let mut parts = [0; 3];
        let mut spans = input
            .split(|byte| !byte.is_ascii_digit())
            .filter(|part| !part.is_empty());
        for index in order {
            let part = spans.next()?;
            let mut value = digits(part)?;
            if index == 0 && part.len() == 2 {
                value += EPOCH;
            } else if index == 0 && part.len() != 4 || index != 0 && part.len() > 2 {
                return None;
            }
            parts[index] = value;
        }
        if spans.next().is_some() || !input[0].is_ascii_digit() || !input.last()?.is_ascii_digit() {
            return None;
        }
        Date::from_parts(parts[0], parts[1], parts[2])
    }
}

fn digits(bytes: &[u8]) -> Option<u16> {
    bytes.iter().try_fold(0_u16, |value, byte| {
        if byte.is_ascii_digit() {
            value.checked_mul(10)?.checked_add((byte - b'0').into())
        } else {
            None
        }
    })
}

fn write_digits(bytes: &mut [u8], mut value: u32) {
    for byte in bytes.iter_mut().rev() {
        *byte = b'0' + (value % 10) as u8;
        value /= 10;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_dbf_dates_and_keeps_blank_compatibility() {
        for blank in [b"".as_slice(), b"        ", b"00000000"] {
            assert_eq!(Date::from_dbf(blank).unwrap().dbf(), *b"        ");
        }
        for invalid in [
            b"19000229",
            b"20000230",
            b"20240001",
            b"20241301",
            b"00000101",
            b"202401zz",
        ] {
            assert!(Date::from_dbf(invalid).is_none());
        }
        let leap = Date::from_dbf(b"20000229").unwrap();
        assert_eq!(leap.dbf(), *b"20000229");
        assert_eq!(leap.offset(1, false).unwrap().dbf(), *b"20000301");
        assert_eq!(leap.offset(1, true).unwrap().dbf(), *b"20000228");
        assert_eq!(leap.offset(366, false).unwrap().difference(leap), 366);
    }

    #[test]
    fn bounds_date_arithmetic_without_losing_signed_offsets() {
        let first = Date::from_dbf(b"00010101").unwrap();
        let last = Date::from_dbf(b"99991231").unwrap();
        assert!(first.offset(-1, false).is_none());
        assert!(last.offset(-1, true).is_none());
        assert!(last.offset(i64::MIN, true).is_none());
        assert!(first.offset(i64::MAX, false).is_none());
        assert_eq!(first.offset(last.difference(first), false), Some(last));
    }
}
