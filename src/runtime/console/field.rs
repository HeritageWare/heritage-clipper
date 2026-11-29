use std::rc::Rc;

use heritage_dos_console::{COLS, CodePage, KeyCode, KeyEvent, ROWS, ScreenBuffer, encode_char};

use super::{Colors, Position};
use crate::Error;
use crate::runtime::Slot;
use crate::runtime::date::DateSettings;
use crate::runtime::picture::{Picture, Rule};

pub(super) struct Field {
    position: Position,
    slot: Slot,
    spec: Rc<[u8]>,
    colors: Colors,
    dates: DateSettings,
    picture: Picture,
    bytes: Vec<u8>,
    editable: Vec<(usize, Rule)>,
    caret: usize,
    offset: usize,
    width: usize,
    dirty: bool,
    fresh: bool,
    negative: bool,
}

impl Field {
    pub fn new(
        line: usize,
        position: Position,
        slot: Slot,
        spec: Option<&[u8]>,
        colors: Colors,
        dates: DateSettings,
    ) -> Result<Self, Error> {
        if position.row >= ROWS || position.col >= COLS {
            return Err(Error::new(line, "GET starts outside the screen"));
        }
        let spec = Rc::from(spec.unwrap_or_default());
        let picture = Picture::new(line, &slot.borrow(), &spec, dates)?;
        let mut field = Self {
            position,
            slot,
            spec,
            colors,
            dates,
            picture,
            bytes: Vec::new(),
            editable: Vec::new(),
            caret: 0,
            offset: 0,
            width: 0,
            dirty: false,
            fresh: false,
            negative: false,
        };
        field.refresh(line)?;
        Ok(field)
    }

    fn refresh(&mut self, line: usize) -> Result<(), Error> {
        let available = COLS - self.position.col;
        let value = self.slot.borrow();
        self.bytes = self.picture.buffer(&value, true);
        self.width = self
            .picture
            .width()
            .unwrap_or(available)
            .min(self.bytes.len() + self.picture.decoration_width())
            .min(available);
        self.editable = self
            .picture
            .editable()
            .take_while(|(column, _)| self.picture.width().is_some() || *column < available)
            .collect();
        if self.editable.is_empty() {
            return Err(Error::new(line, "GET needs a nonempty editable field"));
        }
        self.caret = self.caret.min(self.editable.len() - 1);
        self.dirty = false;
        self.fresh = self.picture.numeric() || self.picture.clears();
        self.negative = value.numeric().is_some_and(|value| value < 0.into());
        drop(value);
        self.scroll();
        Ok(())
    }

    pub fn reset(&mut self, line: usize) -> Result<(), Error> {
        self.picture = Picture::new(line, &self.slot.borrow(), &self.spec, self.dates)?;
        self.refresh(line)
    }

    pub fn render(&self, buffer: &mut ScreenBuffer, active: bool) {
        let attr = if active {
            self.colors.enhanced
        } else {
            self.colors.unselected.unwrap_or(self.colors.standard)
        };
        let bytes = if self.dirty || active && self.picture.left_justified() && !self.fresh {
            self.picture.display_buffer(&self.bytes, self.negative)
        } else {
            self.picture.formatted(&self.slot.borrow())
        };
        let offset = if active { self.offset } else { 0 };
        let end = (offset + self.width).min(bytes.len());
        let mut visible = bytes.get(offset..end).unwrap_or_default().to_vec();
        visible.resize(self.width, b' ');
        buffer.write_bytes(self.position.row, self.position.col, &visible, attr);
    }

    pub fn place_cursor(&self, buffer: &mut ScreenBuffer) {
        buffer.set_cursor(
            self.position.row,
            self.position.col + self.editable[self.caret].0 - self.offset,
        );
    }

    pub fn valid(&self) -> bool {
        !self.dirty
            || self
                .picture
                .edited_value(&self.bytes, self.negative)
                .is_some()
    }

    pub fn commit(&self) {
        if self.dirty {
            *self.slot.borrow_mut() = self
                .picture
                .edited_value(&self.bytes, self.negative)
                .expect("READ only commits valid fields");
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
            KeyCode::Delete => self.delete(),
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
        self.fresh = false;
        self.scroll();
    }

    fn scroll(&mut self) {
        let column = self.editable[self.caret].0;
        self.offset = self
            .offset
            .min(column)
            .max((column + 1).saturating_sub(self.width));
    }

    fn edit_range_end(&self) -> usize {
        self.picture
            .point()
            .filter(|&point| self.editable[self.caret].0 < point)
            .map_or(self.editable.len(), |point| {
                self.editable.partition_point(|(col, _)| *col < point)
            })
    }

    fn delete(&mut self) {
        let end = self.edit_range_end();
        let cells = &self.editable[self.caret..end];
        for pair in cells.windows(2) {
            self.bytes[pair[0].0] = self.bytes[pair[1].0];
        }
        self.bytes[cells.last().unwrap().0] = b' ';
        if self.picture.numeric() && self.bytes.iter().all(|byte| !byte.is_ascii_digit()) {
            self.negative = false;
        }
        self.picture.synchronize_logical(&mut self.bytes, b'F');
        self.fresh = false;
        self.dirty = true;
    }

    fn begin_input(&mut self) -> bool {
        let fresh = self.fresh;
        if fresh {
            self.bytes = self.picture.empty_buffer();
            self.negative = false;
        }
        self.fresh = false;
        self.dirty = true;
        fresh
    }

    fn type_byte(&mut self, byte: u8, insert: bool) {
        if self.picture.numeric() && self.caret == 0 && matches!(byte, b'-' | b'+') {
            self.begin_input();
            self.negative = byte == b'-';
            return;
        }
        if let Some(point) = self.picture.decimal_column(byte) {
            let fraction = self.editable.partition_point(|(column, _)| *column < point);
            if fraction < self.editable.len() {
                if self.fresh {
                    self.begin_input();
                }
                self.move_to(fraction);
            }
            return;
        }
        let (column, rule) = self.editable[self.caret];
        let Some(byte) = self.picture.input(rule, byte) else {
            return;
        };
        let fresh = self.begin_input();
        if insert && !fresh {
            let end = self.edit_range_end();
            for pair in self.editable[self.caret..end].windows(2).rev() {
                self.bytes[pair[1].0] = self.bytes[pair[0].0];
            }
        }
        self.bytes[column] = byte;
        self.picture.synchronize_logical(&mut self.bytes, byte);
        self.move_to((self.caret + 1).min(self.editable.len() - 1));
    }
}
