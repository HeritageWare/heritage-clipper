use std::rc::Rc;

use heritage_dos_console::{CodePage, decode_byte, encode_char};

use super::Value;
use crate::Error;

#[derive(Clone, Copy)]
pub(super) enum Rule {
    Any,
    Upper,
    Digit,
    Logical,
    Literal(u8),
}

impl Rule {
    pub fn input(self, byte: u8) -> Option<u8> {
        match self {
            Self::Any => Some(byte),
            Self::Upper => Some(change_case(byte, true)),
            Self::Digit => byte.is_ascii_digit().then_some(byte),
            Self::Logical => match byte.to_ascii_uppercase() {
                b'Y' | b'T' => Some(b'T'),
                b'N' | b'F' => Some(b'F'),
                _ => None,
            },
            Self::Literal(_) => None,
        }
    }
}

pub(super) enum Picture {
    Text(Vec<Rule>),
    Number(usize),
    Logical,
}

impl Picture {
    pub fn new(line: usize, value: &Value, spec: &[u8]) -> Result<Self, Error> {
        let (uppercase, mask) = if let Some(mask) = spec.strip_prefix(b"@!") {
            (true, mask.trim_ascii_start())
        } else {
            (false, spec)
        };
        match value {
            Value::Text(value) => {
                let rules = if mask.is_empty() {
                    let rule = if uppercase { Rule::Upper } else { Rule::Any };
                    vec![rule; value.len()]
                } else {
                    mask.iter()
                        .map(|&byte| match byte {
                            b'!' => Rule::Upper,
                            b'9' => Rule::Digit,
                            b'L' | b'l' => Rule::Logical,
                            _ => Rule::Literal(byte),
                        })
                        .collect()
                };
                Ok(Self::Text(rules))
            }
            Value::Integer(_) if mask.is_empty() || mask.iter().all(|byte| *byte == b'9') => {
                Ok(Self::Number(if mask.is_empty() { 10 } else { mask.len() }))
            }
            Value::Logical(_) if mask.is_empty() || mask.eq_ignore_ascii_case(b"L") => {
                Ok(Self::Logical)
            }
            _ => Err(Error::new(line, "unsupported value or PICTURE mask")),
        }
    }

    pub fn format(&self, value: &Value) -> Vec<u8> {
        match (self, value) {
            (Self::Text(rules), Value::Text(value)) => {
                let mut bytes = value.iter().copied();
                rules
                    .iter()
                    .map(|rule| match rule {
                        Rule::Literal(byte) => *byte,
                        rule => bytes
                            .next()
                            .and_then(|byte| rule.input(byte))
                            .unwrap_or(b' '),
                    })
                    .collect()
            }
            (Self::Number(width), Value::Integer(value)) => format_number(*value, *width, 0),
            (Self::Logical, Value::Logical(value)) => vec![if *value { b'T' } else { b'F' }],
            _ => unreachable!("picture requires the value type it was constructed for"),
        }
    }

    pub fn edited_value(&self, bytes: &[u8]) -> Option<Value> {
        match self {
            Self::Text(rules) => {
                let bytes = rules
                    .iter()
                    .zip(bytes)
                    .filter_map(|(rule, &byte)| (!matches!(rule, Rule::Literal(_))).then_some(byte))
                    .collect::<Vec<_>>();
                Some(Value::Text(Rc::from(bytes)))
            }
            Self::Number(_) => {
                let bytes = bytes.trim_ascii();
                if bytes.is_empty() || bytes == b"-" {
                    Some(Value::Integer(0))
                } else {
                    str::from_utf8(bytes).ok()?.parse().ok().map(Value::Integer)
                }
            }
            Self::Logical => Some(Value::Logical(bytes[0] == b'T')),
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
