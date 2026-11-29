use std::cmp::Ordering;
use std::fmt;
use std::rc::Rc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Value {
    Text(Rc<[u8]>),
    Integer(i64),
    Decimal(Decimal),
    Logical(bool),
    Date([u8; 8]),
    Array(usize),
    Block(usize),
    Browse(usize),
    Column(usize),
    Nil,
}

impl Value {
    pub(super) fn numeric(&self) -> Option<Decimal> {
        match self {
            Self::Integer(value) => Some(Decimal::from(*value)),
            Self::Decimal(value) => Some(*value),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Decimal {
    units: i128,
    scale: u32,
}

impl From<i64> for Decimal {
    fn from(value: i64) -> Self {
        Self {
            units: value.into(),
            scale: 0,
        }
    }
}

impl Decimal {
    const MAX_SCALE: u32 = 18;

    pub(crate) fn parse(source: &str) -> Option<Self> {
        let unsigned = source.strip_prefix(['-', '+']).unwrap_or(source);
        let (whole, fraction) = unsigned.split_once('.').unwrap_or((unsigned, ""));
        let scale = u32::try_from(fraction.len()).ok()?;
        if scale > Self::MAX_SCALE
            || whole.is_empty() && fraction.is_empty()
            || !whole
                .bytes()
                .chain(fraction.bytes())
                .all(|byte| byte.is_ascii_digit())
        {
            return None;
        }
        let digits = format!(
            "{}{whole}{fraction}",
            if source.starts_with('-') { "-" } else { "" }
        );
        Some(Self {
            units: digits.parse().ok()?,
            scale,
        })
    }

    pub(super) fn scale(self) -> usize {
        self.scale as usize
    }

    pub(super) fn integer(self) -> Option<i64> {
        let divisor = 10_i128.pow(self.scale);
        if self.units % divisor != 0 {
            return None;
        }
        (self.units / divisor).try_into().ok()
    }

    pub(super) fn negate(self) -> Option<Self> {
        Some(Self {
            units: self.units.checked_neg()?,
            ..self
        })
    }

    fn aligned(self, scale: u32) -> Option<i128> {
        self.units.checked_mul(10_i128.pow(scale - self.scale))
    }

    pub(super) fn add(self, other: Self, subtract: bool) -> Option<Self> {
        let scale = self.scale.max(other.scale);
        let left = self.aligned(scale)?;
        let right = other.aligned(scale)?;
        let units = if subtract {
            left.checked_sub(right)?
        } else {
            left.checked_add(right)?
        };
        Some(Self { units, scale })
    }

    pub(super) fn multiply(self, other: Self) -> Option<Self> {
        let mut units = self.units.checked_mul(other.units)?;
        let mut scale = self.scale + other.scale;
        while scale > Self::MAX_SCALE && units % 10 == 0 {
            units /= 10;
            scale -= 1;
        }
        (scale <= Self::MAX_SCALE).then_some(Self { units, scale })
    }

    pub(super) fn fixed(self, decimals: usize) -> String {
        let scale = self.scale();
        let negative = self.units < 0;
        let mut magnitude = self.units.unsigned_abs();
        if decimals < scale {
            let divisor = 10_u128.pow((scale - decimals) as u32);
            magnitude = magnitude / divisor + u128::from(magnitude % divisor >= divisor / 2);
        }
        let mut digits = format!("{:0width$}", magnitude, width = scale.min(decimals) + 1);
        digits.extend(std::iter::repeat_n('0', decimals.saturating_sub(scale)));
        if decimals > 0 {
            digits.insert(digits.len() - decimals, '.');
        }
        if negative && magnitude != 0 {
            digits.insert(0, '-');
        }
        digits
    }
}

impl fmt::Display for Decimal {
    fn fmt(&self, writer: &mut fmt::Formatter<'_>) -> fmt::Result {
        let divisor = 10_i128.pow(self.scale);
        if self.units % divisor == 0 {
            write!(writer, "{}", self.units / divisor)
        } else {
            writer.write_str(&self.fixed(self.scale()))
        }
    }
}

impl Ord for Decimal {
    fn cmp(&self, other: &Self) -> Ordering {
        let scale = self.scale.max(other.scale);
        match (self.aligned(scale), other.aligned(scale)) {
            (Some(left), Some(right)) => left.cmp(&right),
            (None, _) => self.units.cmp(&0),
            (_, None) => 0.cmp(&other.units),
        }
    }
}

impl PartialOrd for Decimal {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Decimal {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Decimal {}

pub(super) fn date(bytes: &[u8]) -> Option<[u8; 8]> {
    if bytes.is_empty() || bytes == b"        " || bytes == b"00000000" {
        return Some(*b"        ");
    }
    let date: [u8; 8] = bytes.try_into().ok()?;
    let parse = |digits: &[u8]| -> Option<u16> {
        digits.iter().try_fold(0, |value, byte| {
            byte.is_ascii_digit()
                .then(|| value * 10 + u16::from(byte - b'0'))
        })
    };
    let year = parse(&date[..4])?;
    let month = parse(&date[4..6])?;
    let day = parse(&date[6..])?;
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => {
            29
        }
        2 => 28,
        _ => return None,
    };
    (year != 0 && (1..=days).contains(&day)).then_some(date)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimal_ordering_handles_values_that_cannot_be_aligned() {
        let maximum = Decimal::parse("170141183460469231731687303715884105727").unwrap();
        let negative = maximum.negate().unwrap();
        let fractional = Decimal::parse("0.123456789012345678").unwrap();
        assert!(negative < fractional && fractional < maximum);
        assert_eq!(Decimal::parse("12.00").unwrap(), 12.into());
        assert!(Decimal::parse("++1.00").is_none());
        assert!(Decimal::parse("0.1234567890123456789").is_none());
    }

    #[test]
    fn display_keeps_fractional_precision_and_formats_exact_integers() {
        let decimal = Decimal::parse("-0.0150").unwrap();
        assert_eq!(decimal.to_string(), "-0.0150");
        assert_eq!(decimal.fixed(2), "-0.02");
        assert_eq!(decimal.fixed(1), "0.0");
        assert_eq!(Decimal::parse("100.00").unwrap().to_string(), "100");
        assert_eq!(Decimal::parse("1.234").unwrap().fixed(5), "1.23400");
    }
}
