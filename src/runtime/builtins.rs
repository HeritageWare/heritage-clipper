use std::ops::RangeInclusive;
use std::rc::Rc;
use std::time::Duration;

use heritage_dos_console::{COLS, ROWS};

use super::console::{Position, Rectangle};
use super::date::DateSettings;
use super::picture::{Picture, change_case, format_number};
use super::{MAX_TEXT_BYTES, Output, Value, number, numeric, text};
use crate::Error;

#[derive(Clone, Copy)]
pub(super) enum Builtin {
    SetColor,
    SaveScreen,
    RestScreen,
    Inkey,
    SetCursor,
    Row,
    Col,
    MaxRow,
    MaxCol,
    PadR,
    AllTrim,
    Trim,
    Upper,
    Lower,
    Len,
    Str,
    Val,
    Transform,
    Chr,
}

impl Builtin {
    pub fn named(name: &str) -> Option<Self> {
        Some(match name {
            "SETCOLOR" => Self::SetColor,
            "SAVESCREEN" => Self::SaveScreen,
            "RESTSCREEN" => Self::RestScreen,
            "INKEY" => Self::Inkey,
            "SETCURSOR" => Self::SetCursor,
            "ROW" => Self::Row,
            "COL" => Self::Col,
            "MAXROW" => Self::MaxRow,
            "MAXCOL" => Self::MaxCol,
            "PADR" => Self::PadR,
            "ALLTRIM" => Self::AllTrim,
            "TRIM" => Self::Trim,
            "UPPER" => Self::Upper,
            "LOWER" => Self::Lower,
            "LEN" => Self::Len,
            "STR" => Self::Str,
            "VAL" => Self::Val,
            "TRANSFORM" => Self::Transform,
            "CHR" => Self::Chr,
            _ => return None,
        })
    }

    fn arity(self) -> RangeInclusive<usize> {
        match self {
            Self::SetColor | Self::Inkey | Self::SetCursor => 0..=1,
            Self::MaxCol | Self::MaxRow | Self::Col | Self::Row => 0..=0,
            Self::SaveScreen => 4..=4,
            Self::RestScreen => 5..=5,
            Self::PadR => 2..=3,
            Self::Str => 1..=3,
            Self::Transform => 2..=2,
            _ => 1..=1,
        }
    }

    pub fn execute(
        self,
        line: usize,
        args: &[Value],
        output: &mut Output<'_, '_>,
        dates: DateSettings,
    ) -> Result<Value, Error> {
        if !self.arity().contains(&args.len()) {
            return Err(Error::new(line, "incorrect number of function arguments"));
        }
        let optional = |index| args.get(index).filter(|value| !matches!(value, Value::Nil));
        let rectangle = || -> Result<Rectangle, Error> {
            Ok(Rectangle {
                start: Position::new(line, &args[0], &args[1])?,
                end: Position::new(line, &args[2], &args[3])?,
            })
        };
        match self {
            Self::SetColor => output.console(line)?.set_color(
                line,
                optional(0).map(|value| text(line, value)).transpose()?,
            ),
            Self::SaveScreen => Ok(output.console(line)?.save(rectangle()?)),
            Self::RestScreen => {
                output
                    .console(line)?
                    .restore(line, rectangle()?, text(line, &args[4])?)?;
                Ok(Value::Nil)
            }
            Self::Inkey => {
                let timeout = match optional(0).map(|value| number(line, value)).transpose()? {
                    Some(0) => None,
                    Some(seconds) if seconds > 0 => Some(Duration::from_secs(seconds as u64)),
                    _ => Some(Duration::ZERO),
                };
                Ok(Value::Integer(output.console(line)?.inkey(line, timeout)?))
            }
            Self::SetCursor => {
                let console = output.console(line)?;
                let (_, _, visible) = console.buffer.cursor();
                if let Some(value) = optional(0) {
                    let new = match number(line, value)? {
                        0 => false,
                        1 => true,
                        _ => return Err(Error::new(line, "SETCURSOR requires 0 or 1")),
                    };
                    console.buffer.set_cursor_visible(new);
                }
                Ok(Value::Integer(i64::from(visible)))
            }
            Self::Row | Self::Col => {
                let (row, col, _) = output.console(line)?.buffer.cursor();
                Ok(Value::Integer(i64::from(if matches!(self, Self::Row) {
                    row
                } else {
                    col
                })))
            }
            Self::MaxRow => Ok(Value::Integer(ROWS as i64 - 1)),
            Self::MaxCol => Ok(Value::Integer(COLS as i64 - 1)),
            Self::PadR => {
                let source = text(line, &args[0])?;
                let width = size(line, &args[1])?;
                let padding = optional(2)
                    .map(|value| text(line, value))
                    .transpose()?
                    .and_then(|bytes| bytes.first())
                    .copied()
                    .unwrap_or(b' ');
                let mut result = source[..source.len().min(width)].to_vec();
                result.resize(width, padding);
                Ok(Value::Text(Rc::from(result)))
            }
            Self::AllTrim | Self::Trim => {
                let source = text(line, &args[0])?;
                let end = source
                    .iter()
                    .rposition(|&byte| byte != b' ')
                    .map_or(0, |index| index + 1);
                let start = if matches!(self, Self::AllTrim) {
                    source[..end]
                        .iter()
                        .position(|&byte| byte != b' ')
                        .unwrap_or(end)
                } else {
                    0
                };
                Ok(Value::Text(Rc::from(&source[start..end])))
            }
            Self::Upper | Self::Lower => {
                let upper = matches!(self, Self::Upper);
                let bytes = text(line, &args[0])?
                    .iter()
                    .map(|&byte| change_case(byte, upper))
                    .collect::<Vec<_>>();
                Ok(Value::Text(Rc::from(bytes)))
            }
            Self::Len => Ok(Value::Integer(text(line, &args[0])?.len() as i64)),
            Self::Str => {
                let value = numeric(line, &args[0])?;
                let width = optional(1)
                    .map(|value| size(line, value))
                    .transpose()?
                    .unwrap_or(10);
                let decimals = optional(2)
                    .map(|value| size(line, value))
                    .transpose()?
                    .unwrap_or(0);
                let bytes = if let Value::Integer(integer) = args[0] {
                    format_number(integer, width, decimals)
                } else {
                    let digits = value.fixed(decimals);
                    if digits.len() > width {
                        vec![b'*'; width]
                    } else {
                        let mut bytes = vec![b' '; width - digits.len()];
                        bytes.extend(digits.bytes());
                        bytes
                    }
                };
                Ok(Value::Text(Rc::from(bytes)))
            }
            Self::Val => parse_number(line, text(line, &args[0])?).map(Value::Integer),
            Self::Transform => {
                let mask = text(line, &args[1])?;
                let picture = Picture::new(line, &args[0], mask, dates)?;
                Ok(Value::Text(Rc::from(picture.format(&args[0]))))
            }
            Self::Chr => {
                let byte = u8::try_from(number(line, &args[0])?)
                    .map_err(|_| Error::new(line, "CHR requires a byte value"))?;
                Ok(Value::Text(Rc::from([byte])))
            }
        }
    }
}

fn size(line: usize, value: &Value) -> Result<usize, Error> {
    let number = number(line, value)?;
    usize::try_from(number)
        .ok()
        .filter(|&size| size <= MAX_TEXT_BYTES)
        .ok_or_else(|| Error::new(line, "character value size limit exceeded"))
}

fn parse_number(line: usize, bytes: &[u8]) -> Result<i64, Error> {
    let bytes = bytes.trim_ascii_start();
    let sign = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
    let digits = bytes[sign..]
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if digits == 0 {
        return Ok(0);
    }
    str::from_utf8(&bytes[..sign + digits])
        .ok()
        .and_then(|text| text.parse().ok())
        .ok_or_else(|| Error::new(line, "integer overflow"))
}
