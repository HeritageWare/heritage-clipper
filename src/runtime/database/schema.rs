use std::collections::HashSet;
use std::rc::Rc;

use super::super::language::array_id;
use super::super::text;
use super::storage::Field;
use super::{Error, Runtime, Table, Value, arity, number, with_extension};

impl Runtime<'_, '_, '_> {
    pub(in crate::runtime) fn schema_function(
        &mut self,
        line: usize,
        name: &str,
        args: &[Value],
    ) -> Result<Value, Error> {
        match name {
            "DBCREATE" => {
                arity(line, args, 2, 2)?;
                self.create_table(line, &args[0], &args[1])?;
                Ok(Value::Nil)
            }
            "DBSTRUCT" => {
                arity(line, args, 0, 0)?;
                let definitions: Vec<_> = self.areas.areas[self.areas.current]
                    .iter()
                    .flat_map(|area| &area.table.fields)
                    .map(|field| {
                        vec![
                            Value::Text(Rc::from(field.name.as_bytes())),
                            Value::Text(Rc::from([field.kind])),
                            Value::Integer(field.length as i64),
                            Value::Integer(field.decimals as i64),
                        ]
                    })
                    .collect();
                let fields = definitions
                    .into_iter()
                    .map(|definition| self.new_array(line, definition))
                    .collect::<Result<_, _>>()?;
                self.new_array(line, fields)
            }
            "FCOUNT" => {
                arity(line, args, 0, 0)?;
                let count = self.areas.areas[self.areas.current]
                    .as_ref()
                    .map_or(0, |area| area.table.fields.len());
                Ok(Value::Integer(count as i64))
            }
            "FIELDNAME" | "FIELDGET" | "FIELDPUT" => self.field_function(line, name, args),
            _ => unreachable!(),
        }
    }

    fn field_function(&mut self, line: usize, name: &str, args: &[Value]) -> Result<Value, Error> {
        let count = if name == "FIELDPUT" { 2 } else { 1 };
        arity(line, args, count, count)?;
        let index = number(line, &args[0])?.checked_sub(1);
        let area = self.areas.areas[self.areas.current].as_ref();
        let field = area
            .zip(index.and_then(|index| usize::try_from(index).ok()))
            .and_then(|(area, index)| area.table.fields.get(index));
        if name == "FIELDNAME" {
            return Ok(Value::Text(Rc::from(
                field.map_or(b"".as_slice(), |field| field.name.as_bytes()),
            )));
        }
        let Some(field) = field else {
            return Ok(Value::Nil);
        };
        if name == "FIELDGET" {
            return Ok(self
                .areas
                .field(line, None, &field.name)?
                .unwrap_or(Value::Nil));
        }
        if area.is_some_and(|area| area.record.is_none()) {
            return Ok(Value::Nil);
        }
        let field_name = field.name.clone();
        self.areas.replace(line, None, &field_name, &args[1])?;
        Ok(args[1].clone())
    }

    fn create_table(&self, line: usize, filename: &Value, structure: &Value) -> Result<(), Error> {
        self.areas.check_mutation(line)?;
        if self.areas.preview.is_some() || self.areas.evaluating_dbeval {
            return Err(Error::new(
                line,
                "DBCREATE cannot run inside REPLACE or DBEVAL",
            ));
        }
        let filename = text(line, filename)?;
        if filename.trim_ascii().is_empty() {
            return Err(Error::new(line, "expected a data filename"));
        }
        let definitions = &self.arrays[array_id(line, structure)?];
        if definitions.is_empty() {
            return Err(Error::new(line, "DBCREATE requires at least one field"));
        }
        let mut names = HashSet::new();
        let mut fields = Vec::with_capacity(definitions.len());
        for definition in definitions {
            let items = &self.arrays[array_id(line, definition)?];
            let [name, kind, length, decimals] = items.as_slice() else {
                return Err(Error::new(
                    line,
                    "expected a four-element DBF field definition",
                ));
            };
            let name = text(line, name)?.trim_ascii();
            if name.is_empty()
                || name.len() > 10
                || !name
                    .iter()
                    .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
            {
                return Err(Error::new(line, "invalid DBF field name"));
            }
            let name = String::from_utf8(name.to_ascii_uppercase()).unwrap();
            if !names.insert(name.clone()) {
                return Err(Error::new(line, format!("duplicate DBF field {name}")));
            }
            let kind = text(line, kind)?
                .trim_ascii()
                .first()
                .map_or(0, u8::to_ascii_uppercase);
            let length = usize::try_from(number(line, length)?).unwrap_or(0);
            let decimals = usize::try_from(number(line, decimals)?).unwrap_or(usize::MAX);
            if !Field::valid_width(kind, length, decimals) {
                return Err(Error::new(
                    line,
                    format!("invalid type, length, or decimals for DBF field {name}"),
                ));
            }
            fields.push(Field {
                name,
                kind,
                start: 0,
                length,
                decimals,
            });
        }
        let path = self.areas.path(line, filename, "dbf")?;
        self.areas.check_output_path(line, &path, "DBCREATE")?;
        if fields.iter().any(|field| field.kind == b'M') {
            self.areas
                .check_output_path(line, &with_extension(&path, "dbt"), "DBCREATE")?;
        }
        Table::create(line, path, fields)
    }
}
