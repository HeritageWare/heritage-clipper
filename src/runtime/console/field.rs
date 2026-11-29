use std::rc::Rc;

use heritage_dos_console::{COLS, CodePage, KeyCode, KeyEvent, ROWS, ScreenBuffer, encode_char};

use super::{Colors, Position};
use crate::Error;
use crate::runtime::picture::{Picture, Rule};
use crate::runtime::{Slot, Value};

type EditableCells = Vec<(usize, Rule)>;

pub(super) struct Field {
    position: Position,
    slot: Slot,
    spec: Rc<[u8]>,
    colors: Colors,
    picture: Picture,
    bytes: Vec<u8>,
    editable: EditableCells,
    caret: usize,
    edited: Option<Value>,
    fresh_number: bool,
}

impl Field {
    pub fn new(
        line: usize,
        position: Position,
        slot: Slot,
        spec: Option<&[u8]>,
        colors: Colors,
    ) -> Result<Self, Error> {
        let spec = spec.unwrap_or_default();
        let (picture, bytes, editable) = Self::prepare(line, position, &slot.borrow(), spec)?;
        Ok(Self {
            position,
            slot,
            spec: Rc::from(spec),
            colors,
            fresh_number: matches!(picture, Picture::Number(_)),
            picture,
            bytes,
            editable,
            caret: 0,
            edited: None,
        })
    }

    fn prepare(
        line: usize,
        position: Position,
        value: &Value,
        spec: &[u8],
    ) -> Result<(Picture, Vec<u8>, EditableCells), Error> {
        if position.row >= ROWS || position.col >= COLS {
            return Err(Error::new(line, "GET starts outside the screen"));
        }
        let picture = Picture::new(line, value, spec)?;
        let bytes = picture.format(value);
        let width = bytes.len().min(COLS - position.col);
        let editable: Vec<_> = match &picture {
            Picture::Text(rules) => rules
                .iter()
                .copied()
                .enumerate()
                .take(width)
                .filter(|(_, rule)| !matches!(rule, Rule::Literal(_)))
                .collect(),
            Picture::Number(_) => (0..width).map(|col| (col, Rule::Digit)).collect(),
            Picture::Logical => vec![(0, Rule::Logical)],
        };
        if editable.is_empty() {
            return Err(Error::new(line, "GET needs a nonempty editable field"));
        }
        Ok((picture, bytes, editable))
    }

    pub fn reset(&mut self, line: usize) -> Result<(), Error> {
        (self.picture, self.bytes, self.editable) =
            Self::prepare(line, self.position, &self.slot.borrow(), &self.spec)?;
        self.caret = self.caret.min(self.editable.len() - 1);
        self.edited = None;
        self.fresh_number = matches!(self.picture, Picture::Number(_));
        Ok(())
    }

    pub fn render(&self, buffer: &mut ScreenBuffer, active: bool) {
        let attr = if active {
            self.colors.enhanced
        } else {
            self.colors.unselected.unwrap_or(self.colors.standard)
        };
        buffer.write_bytes(self.position.row, self.position.col, &self.bytes, attr);
    }

    pub fn place_cursor(&self, buffer: &mut ScreenBuffer) {
        buffer.set_cursor(
            self.position.row,
            self.position.col + self.editable[self.caret].0,
        );
    }

    pub fn commit(&self) {
        if let Some(value) = &self.edited {
            *self.slot.borrow_mut() = value.clone();
        }
    }

    pub fn edit(&mut self, event: KeyEvent, insert: bool, page: CodePage) {
        let last = self.editable.len() - 1;
        match event.code {
            KeyCode::Left => self.move_to(self.caret.saturating_sub(1)),
            KeyCode::Right => self.move_to((self.caret + 1).min(last)),
            KeyCode::Home => self.move_to(0),
            KeyCode::End => {
                let after_text = self
                    .editable
                    .iter()
                    .rposition(|(column, _)| self.bytes[*column] != b' ')
                    .map_or(0, |index| (index + 1).min(last));
                self.move_to(after_text);
            }
            KeyCode::Backspace if self.caret > 0 => {
                self.move_to(self.caret - 1);
                self.delete();
            }
            KeyCode::Delete => {
                self.fresh_number = false;
                self.delete();
            }
            KeyCode::Char(ch)
                if !event.modifiers.ctrl && !event.modifiers.alt && !ch.is_control() =>
            {
                if let Some(byte) = encode_char(page, ch) {
                    self.type_byte(byte, insert);
                }
            }
            _ => {}
        }
    }

    fn move_to(&mut self, position: usize) {
        self.caret = position;
        self.fresh_number = false;
    }

    fn delete(&mut self) {
        let mut edited = self.bytes.clone();
        for pair in self.editable[self.caret..].windows(2) {
            edited[pair[0].0] = edited[pair[1].0];
        }
        edited[self.editable.last().unwrap().0] = b' ';
        self.replace(edited);
    }

    fn type_byte(&mut self, byte: u8, insert: bool) {
        let (column, rule) = self.editable[self.caret];
        let byte = if byte == b'-' && self.caret == 0 && matches!(self.picture, Picture::Number(_))
        {
            b'-'
        } else if let Some(byte) = rule.input(byte) {
            byte
        } else {
            return;
        };
        let mut edited = self.bytes.clone();
        if self.fresh_number {
            edited.fill(b' ');
        } else if insert {
            for pair in self.editable[self.caret..].windows(2).rev() {
                edited[pair[1].0] = edited[pair[0].0];
            }
        }
        edited[column] = byte;
        if self.replace(edited) {
            self.move_to((self.caret + 1).min(self.editable.len() - 1));
        }
    }

    fn replace(&mut self, mut bytes: Vec<u8>) -> bool {
        if matches!(self.picture, Picture::Logical) && bytes[0] == b' ' {
            bytes[0] = b'F';
        }
        let Some(value) = self.picture.edited_value(&bytes) else {
            return false;
        };
        self.bytes = bytes;
        self.edited = Some(value);
        true
    }
}
