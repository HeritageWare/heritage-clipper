use std::rc::Rc;

use heritage_dos_console::{KeyCode, KeyEvent, encode_char};

use super::{control_rectangle, visible_start};
use crate::Error;
use crate::runtime::{MAX_TEXT_BYTES, Runtime, Value, language::arity, step, text};

impl Runtime<'_, '_, '_> {
    pub(in crate::runtime) fn memoedit(
        &mut self,
        line: usize,
        args: &[Value],
    ) -> Result<Value, Error> {
        arity(line, args, 5, 6)?;
        let original = text(line, &args[0])?;
        if original.len() > MAX_TEXT_BYTES {
            return Err(Error::new(line, "MEMOEDIT text size limit exceeded"));
        }
        let rectangle = control_rectangle(line, &args[1..], 1)?;
        let editable = match args.get(5) {
            None | Some(Value::Nil | Value::Logical(true)) => true,
            Some(Value::Logical(false)) => false,
            _ => return Err(Error::new(line, "MEMOEDIT edit mode must be logical")),
        };
        let console = self.output.console(line)?;
        let mut memo = Memo::new(original);
        let (mut top, mut left) = (0, 0);
        let height = rectangle.height();
        let width = rectangle.width();
        let (_, _, cursor_visible) = console.buffer.cursor();
        let result = (|| {
            console.buffer.set_cursor_visible(true);
            loop {
                top = visible_start(top, memo.row, height);
                left = visible_start(left, memo.col, width);
                for row in 0..height {
                    let bytes = memo
                        .lines
                        .get(top + row)
                        .and_then(|line| line.bytes.get(left..))
                        .unwrap_or_default();
                    console.control_row(&rectangle, row, bytes, false);
                }
                console.buffer.set_cursor(
                    rectangle.start.row + memo.row - top,
                    rectangle.start.col + memo.col - left,
                );
                let Some(key) = console.key(line, None)? else {
                    return Ok(args[0].clone());
                };
                step(line, &mut self.remaining_steps)?;
                if key.code == KeyCode::Esc {
                    return Ok(args[0].clone());
                }
                if key.modifiers.ctrl && matches!(key.code, KeyCode::Char('w' | 'W')) {
                    return Ok(if editable {
                        memo.finish()
                    } else {
                        args[0].clone()
                    });
                }
                let byte = match key.code {
                    KeyCode::Char(ch) if !ch.is_control() => {
                        encode_char(console.buffer.code_page(), ch)
                    }
                    _ => None,
                };
                memo.key(key, byte, editable);
            }
        })();
        console.buffer.set_cursor_visible(cursor_visible);
        result
    }
}

struct Line {
    bytes: Vec<u8>,
    ending: &'static [u8],
}

struct Memo {
    lines: Vec<Line>,
    ending: &'static [u8],
    length: usize,
    row: usize,
    col: usize,
    preferred_col: usize,
}

impl Memo {
    fn new(original: &[u8]) -> Self {
        let mut rest = original;
        let mut lines = Vec::new();
        while let Some(end) = rest.iter().position(|byte| matches!(byte, b'\r' | b'\n')) {
            let ending: &[u8] = match &rest[end..] {
                [b'\r', b'\n', ..] => b"\r\n",
                [b'\r', ..] => b"\r",
                _ => b"\n",
            };
            lines.push(Line {
                bytes: rest[..end].to_vec(),
                ending,
            });
            rest = &rest[end + ending.len()..];
        }
        let ending = lines.first().map_or(b"\r\n".as_slice(), |line| line.ending);
        lines.push(Line {
            bytes: rest.to_vec(),
            ending: b"",
        });
        Self {
            lines,
            ending,
            length: original.len(),
            row: 0,
            col: 0,
            preferred_col: 0,
        }
    }

    fn finish(self) -> Value {
        let mut bytes = Vec::with_capacity(self.length);
        for line in self.lines {
            bytes.extend_from_slice(&line.bytes);
            bytes.extend_from_slice(line.ending);
        }
        Value::Text(Rc::from(bytes))
    }

    fn key(&mut self, key: KeyEvent, byte: Option<u8>, editable: bool) {
        let len = self.lines[self.row].bytes.len();
        match key.code {
            KeyCode::Up | KeyCode::Down => {
                self.row = if key.code == KeyCode::Up {
                    self.row.saturating_sub(1)
                } else {
                    (self.row + 1).min(self.lines.len() - 1)
                };
                self.col = self.preferred_col.min(self.lines[self.row].bytes.len());
                return;
            }
            KeyCode::Home => self.col = 0,
            KeyCode::End => self.col = len,
            KeyCode::Left if self.col > 0 => self.col -= 1,
            KeyCode::Left if self.row > 0 => {
                self.row -= 1;
                self.col = self.lines[self.row].bytes.len();
            }
            KeyCode::Right if self.col < len => self.col += 1,
            KeyCode::Right if self.row + 1 < self.lines.len() => {
                self.row += 1;
                self.col = 0;
            }
            KeyCode::Backspace if editable && self.col > 0 => {
                self.col -= 1;
                self.lines[self.row].bytes.remove(self.col);
                self.length -= 1;
            }
            KeyCode::Backspace if editable && self.row > 0 => {
                self.row -= 1;
                self.col = self.lines[self.row].bytes.len();
                self.join();
            }
            KeyCode::Delete if editable && self.col < len => {
                self.lines[self.row].bytes.remove(self.col);
                self.length -= 1;
            }
            KeyCode::Delete if editable && self.row + 1 < self.lines.len() => self.join(),
            KeyCode::Enter if editable && self.length + self.ending.len() <= MAX_TEXT_BYTES => {
                let current = &mut self.lines[self.row];
                let next = Line {
                    bytes: current.bytes.split_off(self.col),
                    ending: std::mem::replace(&mut current.ending, self.ending),
                };
                self.row += 1;
                self.col = 0;
                self.lines.insert(self.row, next);
                self.length += self.ending.len();
            }
            KeyCode::Char(_) if editable && !key.modifiers.ctrl && !key.modifiers.alt => {
                if let Some(byte) = byte.filter(|_| self.length < MAX_TEXT_BYTES) {
                    self.lines[self.row].bytes.insert(self.col, byte);
                    self.col += 1;
                    self.length += 1;
                }
            }
            _ => return,
        }
        self.preferred_col = self.col;
    }

    fn join(&mut self) {
        let next = self.lines.remove(self.row + 1);
        let current = &mut self.lines[self.row];
        self.length -= current.ending.len();
        current.ending = next.ending;
        current.bytes.extend(next.bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(memo: Memo) -> Rc<[u8]> {
        let Value::Text(bytes) = memo.finish() else {
            unreachable!()
        };
        bytes
    }

    #[test]
    fn keeps_mixed_breaks_and_cp437_bytes_until_they_are_edited() {
        let source = b"A\r\n\x82\nC\rD";
        assert_eq!(&*bytes(Memo::new(source)), source);
        let mut memo = Memo::new(source);
        memo.key(KeyEvent::key(KeyCode::End), None, true);
        memo.key(KeyEvent::key(KeyCode::Delete), None, true);
        memo.key(KeyEvent::key(KeyCode::Right), None, true);
        memo.key(KeyEvent::key(KeyCode::Right), None, true);
        memo.key(KeyEvent::key(KeyCode::Backspace), None, true);
        assert_eq!(&*bytes(memo), b"A\x82C\rD");
    }

    #[test]
    fn limits_insertions_and_allows_replacement_at_the_text_limit() {
        let mut memo = Memo::new(&[b'a'; MAX_TEXT_BYTES]);
        memo.key(KeyEvent::char('b'), Some(b'b'), true);
        memo.key(KeyEvent::key(KeyCode::Enter), None, true);
        assert_eq!(memo.lines.len(), 1);
        assert_eq!(memo.col, 0);
        memo.key(KeyEvent::key(KeyCode::Delete), None, true);
        memo.key(KeyEvent::char('b'), Some(b'b'), true);
        let result = bytes(memo);
        assert_eq!(result.len(), MAX_TEXT_BYTES);
        assert_eq!(&result[..2], b"ba");
    }
}
