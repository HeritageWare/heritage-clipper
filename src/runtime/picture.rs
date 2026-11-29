use std::rc::Rc;

use heritage_dos_console::{CodePage, decode_byte, encode_char};

use super::date::DateSettings;
use super::{Decimal, Value};
use crate::Error;

#[derive(Clone, Copy)]
pub(super) enum Rule {
    Any,
    Upper,
    Alpha,
    Alphanumeric,
    Digit,
    SignedDigit,
    Logical,
    YesNo,
    Literal(u8),
}

impl Rule {
    pub fn input(self, byte: u8) -> Option<u8> {
        let letter = || decode_byte(CodePage::Cp437, byte).is_alphabetic();
        match self {
            Self::Any => Some(byte),
            Self::Upper => Some(change_case(byte, true)),
            Self::Alpha => letter().then_some(byte),
            Self::Alphanumeric => (byte.is_ascii_digit() || letter()).then_some(byte),
            Self::Digit => byte.is_ascii_digit().then_some(byte),
            Self::SignedDigit => (byte.is_ascii_digit() || b" +-".contains(&byte)).then_some(byte),
            Self::Logical => logical(byte).map(|yes| if yes { b'T' } else { b'F' }),
            Self::YesNo => match byte.to_ascii_uppercase() {
                yes_no @ (b'Y' | b'N') => Some(yes_no),
                _ => None,
            },
            Self::Literal(_) => None,
        }
    }

    fn text(byte: u8) -> Self {
        match byte.to_ascii_uppercase() {
            b'X' => Self::Any,
            b'!' => Self::Upper,
            b'A' => Self::Alpha,
            b'N' => Self::Alphanumeric,
            b'9' => Self::Digit,
            b'#' => Self::SignedDigit,
            b'L' => Self::Logical,
            b'Y' => Self::YesNo,
            _ => Self::Literal(byte),
        }
    }
}

fn logical(byte: u8) -> Option<bool> {
    match byte.to_ascii_uppercase() {
        b'T' | b'Y' => Some(true),
        b'F' | b'N' => Some(false),
        _ => None,
    }
}

#[derive(Default)]
struct Functions {
    upper: bool,
    retain: bool,
    clear: bool,
    european: bool,
    blank_zero: bool,
    width: Option<usize>,
    left: bool,
    credit: bool,
    debit: bool,
}

impl Functions {
    fn parse(line: usize, spec: &[u8]) -> Result<(Self, &[u8]), Error> {
        let mut functions = Self::default();
        let Some(spec) = spec.strip_prefix(b"@") else {
            return Ok((functions, spec));
        };
        let end = spec
            .iter()
            .position(u8::is_ascii_whitespace)
            .unwrap_or(spec.len());
        let mut codes = spec[..end].iter().copied().peekable();
        while let Some(code) = codes.next() {
            match code.to_ascii_uppercase() {
                b'!' => functions.upper = true,
                b'R' => functions.retain = true,
                b'K' => functions.clear = true,
                b'E' => functions.european = true,
                b'Z' => functions.blank_zero = true,
                b'B' => functions.left = true,
                b'C' => functions.credit = true,
                b'X' => functions.debit = true,
                b'S' => {
                    let mut width = 0_usize;
                    while let Some(byte) = codes.next_if(u8::is_ascii_digit) {
                        width = width
                            .saturating_mul(10)
                            .saturating_add((byte - b'0').into());
                    }
                    if width == 0 {
                        return Err(Error::new(line, "@S requires a positive PICTURE width"));
                    }
                    functions.width = Some(width);
                }
                _ => return Err(Error::new(line, "unsupported PICTURE function")),
            }
        }
        Ok((functions, spec[end..].trim_ascii_start()))
    }
}

enum Kind {
    Text,
    Number {
        point: Option<usize>,
        decimals: usize,
    },
    Logical,
    Date(DateSettings),
}

pub(super) struct Picture {
    kind: Kind,
    functions: Functions,
    rules: Vec<Rule>,
}

impl Picture {
    pub fn new(
        line: usize,
        value: &Value,
        spec: &[u8],
        dates: DateSettings,
    ) -> Result<Self, Error> {
        let (functions, mask) = Functions::parse(line, spec)?;
        let (kind, rules) = match value {
            Value::Text(value) | Value::Memo(value) => {
                let rules = if mask.is_empty() {
                    vec![Rule::Any; value.len()]
                } else {
                    mask.iter().copied().map(Rule::text).collect()
                };
                (Kind::Text, rules)
            }
            Value::Integer(_) | Value::Decimal(_) => {
                let default_mask;
                let mask = if mask.is_empty() {
                    default_mask = {
                        let decimals = value.numeric().unwrap().scale();
                        let mut mask = vec![b'9'; 10];
                        if decimals > 0 {
                            mask.push(b'.');
                            mask.resize(mask.len() + decimals, b'9');
                        }
                        mask
                    };
                    &default_mask
                } else {
                    mask
                };
                let point = mask.iter().position(|&byte| byte == b'.');
                let digit = |byte| matches!(byte, b'9' | b'#');
                let decimals = point.map_or(0, |point| {
                    mask[point + 1..]
                        .iter()
                        .filter(|&&byte| digit(byte))
                        .count()
                });
                if decimals > 18 || !mask.iter().copied().any(digit) {
                    return Err(Error::new(
                        line,
                        "numeric PICTURE needs digit positions and at most 18 decimals",
                    ));
                }
                let rules = mask
                    .iter()
                    .map(|&byte| {
                        if digit(byte) {
                            Rule::Digit
                        } else if functions.european && byte == b'.' {
                            Rule::Literal(b',')
                        } else if functions.european && byte == b',' {
                            Rule::Literal(b'.')
                        } else {
                            Rule::Literal(byte)
                        }
                    })
                    .collect();
                (Kind::Number { point, decimals }, rules)
            }
            Value::Logical(_) => {
                let rules = if mask.is_empty() {
                    vec![Rule::Logical]
                } else {
                    mask.iter()
                        .map(|byte| match byte.to_ascii_uppercase() {
                            b'L' | b'#' => Rule::Logical,
                            b'Y' => Rule::YesNo,
                            _ => Rule::Literal(*byte),
                        })
                        .collect()
                };
                (Kind::Logical, rules)
            }
            Value::Date(_) => {
                let mut dates = if functions.european {
                    dates.british()
                } else {
                    dates
                };
                let date_mask = dates.mask();
                let mask = if mask.is_empty() { &date_mask } else { mask };
                let rules: Vec<_> = mask
                    .iter()
                    .map(|&byte| match byte {
                        b'9' | b'#' => Rule::Digit,
                        _ => Rule::Literal(byte),
                    })
                    .collect();
                dates.century = match rules
                    .iter()
                    .filter(|rule| matches!(rule, Rule::Digit))
                    .count()
                {
                    6 => false,
                    8 => true,
                    _ => {
                        return Err(Error::new(
                            line,
                            "date PICTURE requires six or eight digit positions",
                        ));
                    }
                };
                (Kind::Date(dates), rules)
            }
            _ => return Err(Error::new(line, "unsupported value for PICTURE")),
        };
        Ok(Self {
            kind,
            functions,
            rules,
        })
    }

    pub fn editable(&self) -> impl Iterator<Item = (usize, Rule)> {
        self.rules
            .iter()
            .copied()
            .enumerate()
            .filter(|(_, rule)| !matches!(rule, Rule::Literal(_)))
    }

    pub fn width(&self) -> Option<usize> {
        self.functions.width
    }

    pub fn clears(&self) -> bool {
        self.functions.clear
    }

    pub fn numeric(&self) -> bool {
        matches!(self.kind, Kind::Number { .. })
    }

    pub fn left_justified(&self) -> bool {
        self.numeric() && self.functions.left
    }

    pub fn input(&self, rule: Rule, byte: u8) -> Option<u8> {
        rule.input(byte).map(|byte| {
            if self.functions.upper {
                change_case(byte, true)
            } else {
                byte
            }
        })
    }

    pub fn decimal_column(&self, byte: u8) -> Option<usize> {
        match self.kind {
            Kind::Number {
                point: Some(point),
                decimals,
            } if decimals != 0
                && matches!(self.rules[point], Rule::Literal(separator) if separator == byte) =>
            {
                Some(point)
            }
            _ => None,
        }
    }

    pub fn empty_buffer(&self) -> Vec<u8> {
        self.rules
            .iter()
            .map(|rule| match rule {
                Rule::Literal(byte) => *byte,
                _ => b' ',
            })
            .collect()
    }

    pub fn buffer(&self, value: &Value, editing: bool) -> Vec<u8> {
        let mut bytes = self.empty_buffer();
        match (&self.kind, value) {
            (Kind::Text, Value::Text(value) | Value::Memo(value)) => {
                let mut input = value.iter().copied();
                for (rule, output) in self.rules.iter().zip(&mut bytes) {
                    if matches!(rule, Rule::Literal(_)) {
                        if !self.functions.retain {
                            input.next();
                        }
                    } else if let Some(byte) = input.next() {
                        *output = match (rule, byte) {
                            (Rule::YesNo, byte) => {
                                if logical(byte) == Some(true) {
                                    b'Y'
                                } else {
                                    b'N'
                                }
                            }
                            (Rule::Upper, byte) => change_case(byte, true),
                            (_, byte) if self.functions.upper => change_case(byte, true),
                            _ => byte,
                        };
                    }
                }
            }
            (Kind::Number { point, decimals }, _) => {
                let value = value.numeric().unwrap();
                let fixed = value.fixed(*decimals);
                let fixed = if self.functions.debit || editing {
                    fixed.trim_start_matches('-')
                } else {
                    fixed.as_str()
                };
                let (whole, fraction) = fixed.split_once('.').unwrap_or((fixed, ""));
                let split = point.unwrap_or(self.rules.len());
                let whole_cells = || self.editable().take_while(|(at, _)| *at < split);
                let whole = if whole == "0" && whole_cells().next().is_none() {
                    ""
                } else {
                    whole
                };
                if whole.len() > whole_cells().count() {
                    for (column, _) in self.editable() {
                        bytes[column] = b'*';
                    }
                } else {
                    let padding = whole_cells().count() - whole.len();
                    for ((column, _), digit) in whole_cells().skip(padding).zip(whole.bytes()) {
                        bytes[column] = digit;
                    }
                    for ((column, _), digit) in self
                        .editable()
                        .filter(|(at, _)| *at > split)
                        .zip(fraction.bytes())
                    {
                        bytes[column] = digit;
                    }
                }
            }
            (Kind::Logical, Value::Logical(value)) => {
                for (column, rule) in self.editable() {
                    bytes[column] = match (rule, value) {
                        (Rule::YesNo, true) => b'Y',
                        (Rule::YesNo, false) => b'N',
                        (_, true) => b'T',
                        (_, false) => b'F',
                    };
                }
            }
            (Kind::Date(dates), Value::Date(date)) => {
                for ((column, _), digit) in self.editable().zip(
                    dates
                        .format(*date)
                        .into_iter()
                        .filter(|byte| byte.is_ascii_digit() || *byte == b' '),
                ) {
                    bytes[column] = digit;
                }
            }
            _ => unreachable!("PICTURE requires its original value type"),
        }
        bytes
    }

    pub fn format(&self, value: &Value) -> Vec<u8> {
        let mut bytes = self.formatted(value);
        if let Some(width) = self.width() {
            bytes.truncate(width);
        }
        bytes
    }

    pub fn formatted(&self, value: &Value) -> Vec<u8> {
        let mut bytes = self.buffer(value, false);
        if let Some(value) = value.numeric() {
            self.group_digits(&mut bytes);
            if self.functions.blank_zero && value == 0.into() {
                bytes.fill(b' ');
            } else {
                if self.functions.left {
                    let spaces = bytes.iter().take_while(|&&byte| byte == b' ').count();
                    bytes.rotate_left(spaces);
                }
                self.accounting_suffix(&mut bytes, value);
            }
        }
        bytes
    }

    pub fn display_buffer(&self, bytes: &[u8], negative: bool) -> Vec<u8> {
        let mut display = bytes.to_vec();
        self.group_digits(&mut display);
        if self.numeric() && negative && !self.functions.debit {
            let end = self.point().unwrap_or(bytes.len());
            let sign = display[..end]
                .iter()
                .position(u8::is_ascii_digit)
                .unwrap_or(end);
            if sign > 0 && display[sign - 1] == b' ' {
                display[sign - 1] = b'-';
            }
        }
        if self.decoration_width() > 0
            && let Some(value) = self
                .edited_value(bytes, negative)
                .and_then(|value| value.numeric())
        {
            self.accounting_suffix(&mut display, value);
        }
        display
    }

    fn accounting_suffix(&self, bytes: &mut Vec<u8>, value: Decimal) {
        if self.functions.credit && value > 0.into() {
            bytes.extend_from_slice(b" CR");
        } else if self.functions.debit && value < 0.into() {
            bytes.extend_from_slice(b" DB");
        }
    }

    pub fn point(&self) -> Option<usize> {
        match self.kind {
            Kind::Number { point, .. } => point,
            _ => None,
        }
    }

    fn group_digits(&self, bytes: &mut [u8]) {
        let Kind::Number { point, .. } = self.kind else {
            return;
        };
        let grouping = if self.functions.european { b'.' } else { b',' };
        let integral_end = point.unwrap_or(bytes.len());
        let mut has_digits = false;
        for column in 0..integral_end {
            let byte = bytes[column];
            if matches!(self.rules[column], Rule::Literal(literal) if literal == grouping) {
                if !has_digits {
                    bytes[column] = b' ';
                    if column > 0 && bytes[column - 1] == b'-' {
                        bytes.swap(column - 1, column);
                    }
                }
            } else if byte.is_ascii_digit() || byte == b'*' {
                has_digits = true;
            }
        }
    }

    pub fn edited_value(&self, bytes: &[u8], negative: bool) -> Option<Value> {
        match self.kind {
            Kind::Text => {
                let text = if self.functions.retain {
                    self.editable()
                        .map(|(column, _)| bytes[column])
                        .collect::<Vec<_>>()
                } else {
                    bytes.to_vec()
                };
                Some(Value::Text(Rc::from(text)))
            }
            Kind::Number { point, decimals } => {
                let split = point.unwrap_or(bytes.len());
                let mut whole: Vec<_> = self
                    .editable()
                    .take_while(|(at, _)| *at < split)
                    .map(|(column, _)| bytes[column])
                    .filter(|&byte| byte != b' ')
                    .collect();
                if whole.is_empty() {
                    whole.push(b'0');
                }
                if negative {
                    whole.insert(0, b'-');
                }
                if decimals == 0 {
                    return str::from_utf8(&whole)
                        .ok()?
                        .parse()
                        .ok()
                        .map(Value::Integer);
                }
                whole.push(b'.');
                whole.extend(
                    self.editable()
                        .filter(|(at, _)| *at > split)
                        .map(|(column, _)| match bytes[column] {
                            b' ' => b'0',
                            byte => byte,
                        }),
                );
                Decimal::parse(str::from_utf8(&whole).ok()?).map(Value::Decimal)
            }
            Kind::Logical => Some(Value::Logical(
                self.editable()
                    .any(|(column, _)| matches!(bytes[column], b'T' | b'Y')),
            )),
            Kind::Date(dates) => {
                let mut digits = self.editable().map(|(column, _)| bytes[column]);
                let mut formatted = dates.mask();
                for byte in &mut formatted {
                    if *byte == b'9' {
                        *byte = digits.next()?;
                    }
                }
                if formatted.iter().all(|byte| !byte.is_ascii_digit()) {
                    return Some(Value::Date(Default::default()));
                }
                if formatted.contains(&b' ') {
                    return None;
                }
                dates.parse(&formatted).map(Value::Date)
            }
        }
    }

    pub fn synchronize_logical(&self, bytes: &mut [u8], byte: u8) {
        if matches!(self.kind, Kind::Logical) {
            let value = logical(byte).unwrap_or(false);
            bytes.copy_from_slice(&self.buffer(&Value::Logical(value), true));
        }
    }

    pub fn decoration_width(&self) -> usize {
        if self.numeric() && (self.functions.credit || self.functions.debit) {
            3
        } else {
            0
        }
    }
}

pub(super) fn format_number(value: i64, width: usize, decimals: usize) -> Vec<u8> {
    let mut digits = value.to_string().into_bytes();
    if decimals > 0 {
        digits.push(b'.');
        digits.resize(digits.len() + decimals, b'0');
    }
    if digits.len() > width {
        return vec![b'*'; width];
    }
    let mut bytes = vec![b' '; width - digits.len()];
    bytes.extend_from_slice(&digits);
    bytes
}

pub(super) fn change_case(byte: u8, uppercase: bool) -> u8 {
    if byte.is_ascii() {
        return if uppercase {
            byte.to_ascii_uppercase()
        } else {
            byte.to_ascii_lowercase()
        };
    }
    let ch = decode_byte(CodePage::Cp437, byte);
    let case = if uppercase {
        let mut chars = ch.to_uppercase();
        chars.next().filter(|_| chars.next().is_none())
    } else {
        let mut chars = ch.to_lowercase();
        chars.next().filter(|_| chars.next().is_none())
    };
    case.and_then(|ch| encode_char(CodePage::Cp437, ch))
        .unwrap_or(byte)
}
