use std::rc::Rc;

use super::{Cursor, Expression, Token, leading, tokenize};
use crate::Error;
use crate::runtime::Value;

#[derive(Debug)]
pub(crate) enum DatabaseCommand {
    Use(Option<(String, Option<String>, bool)>),
    Select(Expression),
    Navigate(Navigation),
    SetDeleted(bool),
    SetSoftSeek(bool),
    SetFilter(Option<(Expression, String)>),
    Append,
    Unlock(bool),
    Transfer {
        append: bool,
        path: Expression,
        format: TransferFormat,
        condition: Option<Expression>,
    },
    Compact {
        zap: bool,
    },
    Locate(Option<RecordScope>),
    List {
        values: Vec<Expression>,
        number: bool,
        scope: RecordScope,
    },
    Count {
        target: String,
        scope: RecordScope,
    },
    Aggregate {
        values: Vec<Expression>,
        targets: Vec<String>,
        average: bool,
        scope: RecordScope,
    },
    Replace(Vec<(FieldTarget, Expression)>),
    MarkDeleted(bool),
    Index(String, String),
    SetIndex(Vec<String>),
    SetOrder(Expression),
    SetRelation(Option<(Expression, String)>),
    Seek(Expression),
}

#[derive(Debug)]
pub(crate) enum TransferFormat {
    Dbf,
    Sdf,
    Delimited { quote: u8, separator: u8 },
}

#[derive(Debug, Default)]
pub(crate) struct RecordScope {
    pub condition: Option<Expression>,
    pub stop: Option<Expression>,
    pub range: ScopeRange,
}

#[derive(Debug, Default)]
pub(crate) enum ScopeRange {
    #[default]
    Default,
    All,
    Rest,
    Next(Expression),
    Record(Expression),
}

#[derive(Debug)]
pub(crate) struct FieldTarget {
    pub alias: Option<String>,
    pub name: String,
}

#[derive(Debug)]
pub(crate) enum Navigation {
    Top,
    Bottom,
    Go(Expression),
    Skip(Option<Expression>),
}

impl Cursor<'_> {
    pub(super) fn database_command(&mut self) -> Result<Option<DatabaseCommand>, Error> {
        use DatabaseCommand::*;
        let tokens = self.tokens;
        if matches!(
            tokens.get(1),
            Some(Token::Assign | Token::Open | Token::Bracket | Token::Arrow | Token::Colon)
        ) {
            return Ok(None);
        }
        let command = if leading(tokens, "USE") {
            if tokens.len() == 1 {
                Use(None)
            } else {
                let path = self.filename(&["ALIAS", "NEW"])?;
                let mut alias = None;
                let mut new = false;
                loop {
                    if alias.is_none() && self.take_word("ALIAS") {
                        alias = Some(self.name()?);
                    } else if !new && self.take_word("NEW") {
                        new = true;
                    } else {
                        break;
                    }
                }
                Use(Some((path, alias, new)))
            }
        } else if leading(tokens, "SELECT") {
            Select(self.expression(0, 0)?)
        } else if leading(tokens, "GO") || leading(tokens, "GOTO") {
            Navigate(if self.take_word("TOP") {
                Navigation::Top
            } else if self.take_word("BOTTOM") {
                Navigation::Bottom
            } else {
                Navigation::Go(self.expression(0, 0)?)
            })
        } else if leading(tokens, "SKIP") {
            Navigate(Navigation::Skip(
                (tokens.len() > 1)
                    .then(|| self.expression(0, 0))
                    .transpose()?,
            ))
        } else if leading(tokens, "APPEND") && self.take_word("BLANK") {
            Append
        } else if leading(tokens, "UNLOCK") {
            Unlock(self.take_word("ALL"))
        } else if (leading(tokens, "APPEND") && self.take_word("FROM"))
            || (leading(tokens, "COPY") && self.take_word("TO"))
        {
            self.transfer(leading(tokens, "APPEND"))?
        } else if leading(tokens, "ZAP") || leading(tokens, "PACK") {
            Compact {
                zap: leading(tokens, "ZAP"),
            }
        } else if leading(tokens, "LOCATE") {
            Locate(Some(self.record_scope()?))
        } else if leading(tokens, "CONTINUE") {
            Locate(None)
        } else if leading(tokens, "LIST") {
            let mut number = !self.take_word("OFF");
            let values = if self.position == tokens.len()
                || ["FOR", "WHILE", "ALL", "REST", "NEXT", "RECORD"]
                    .iter()
                    .any(|word| leading(&tokens[self.position..], word))
            {
                Vec::new()
            } else {
                self.expression_list()?
            };
            let mut scope = self.record_scope()?;
            if self.take_word("OFF") {
                number = false;
                self.scope_clauses(&mut scope)?;
            }
            List {
                values,
                number,
                scope,
            }
        } else if leading(tokens, "COUNT") {
            let mut scope = self.record_scope()?;
            self.require_word("TO")?;
            let target = self.name()?;
            self.scope_clauses(&mut scope)?;
            Count { target, scope }
        } else if leading(tokens, "SUM") || leading(tokens, "AVERAGE") {
            let values = self.expression_list()?;
            let mut scope = self.record_scope()?;
            self.require_word("TO")?;
            let mut targets = vec![self.name()?];
            while self.take(&Token::Comma) {
                targets.push(self.name()?);
            }
            if targets.len() != values.len() {
                return Err(Error::new(
                    self.line,
                    "each expression requires a result variable",
                ));
            }
            self.scope_clauses(&mut scope)?;
            Aggregate {
                values,
                targets,
                average: leading(tokens, "AVERAGE"),
                scope,
            }
        } else if leading(tokens, "REPLACE") {
            let mut pairs = Vec::new();
            loop {
                let first = self.name()?;
                let (alias, name) = if self.take(&Token::Arrow) {
                    (Some(first), self.name()?)
                } else {
                    (None, first)
                };
                self.require_word("WITH")?;
                pairs.push((FieldTarget { alias, name }, self.expression(0, 0)?));
                if !self.take(&Token::Comma) {
                    break;
                }
            }
            Replace(pairs)
        } else if leading(tokens, "DELETE") {
            MarkDeleted(true)
        } else if leading(tokens, "RECALL") {
            MarkDeleted(false)
        } else if leading(tokens, "INDEX") && self.take_word("ON") {
            let start = self.position;
            self.expression(0, 0)?;
            let expression = expression_source(&tokens[start..self.position]);
            self.require_word("TO")?;
            Index(expression, self.filename(&[])?)
        } else if leading(tokens, "SET") && self.take_word("DELETED") {
            SetDeleted(self.toggle()?)
        } else if leading(tokens, "SET") && self.take_word("SOFTSEEK") {
            SetSoftSeek(self.toggle()?)
        } else if leading(tokens, "SET") && self.take_word("FILTER") {
            self.require_word("TO")?;
            SetFilter(if self.position == tokens.len() {
                None
            } else {
                let start = self.position;
                let condition = self.expression(0, 0)?;
                Some((condition, expression_source(&tokens[start..self.position])))
            })
        } else if leading(tokens, "SET") && self.take_word("INDEX") {
            self.require_word("TO")?;
            let mut paths = Vec::new();
            if self.position < tokens.len() {
                loop {
                    paths.push(self.filename(&[])?);
                    if !self.take(&Token::Comma) {
                        break;
                    }
                }
            }
            SetIndex(paths)
        } else if leading(tokens, "SET") && self.take_word("ORDER") {
            self.require_word("TO")?;
            SetOrder(self.expression(0, 0)?)
        } else if leading(tokens, "SET") && self.take_word("RELATION") {
            self.require_word("TO")?;
            if self.position == tokens.len() {
                SetRelation(None)
            } else {
                let expression = self.expression(0, 0)?;
                self.require_word("INTO")?;
                SetRelation(Some((expression, self.name()?)))
            }
        } else if leading(tokens, "SEEK") {
            Seek(self.expression(0, 0)?)
        } else {
            return Ok(None);
        };
        Ok(Some(command))
    }

    fn transfer(&mut self, append: bool) -> Result<DatabaseCommand, Error> {
        let path = if self.take(&Token::Open) {
            let expression = self.expression(0, 0)?;
            self.close_parenthesis()?;
            expression
        } else {
            let filename = self.filename(&["FOR", "SDF", "DELIMITED"])?;
            Expression::Literal(Value::Text(Rc::from(filename.into_bytes())))
        };
        let mut condition = None;
        let mut format = TransferFormat::Dbf;
        loop {
            if condition.is_none() && self.take_word("FOR") {
                condition = Some(self.expression(0, 0)?);
            } else if matches!(format, TransferFormat::Dbf) && self.take_word("SDF") {
                format = TransferFormat::Sdf;
            } else if matches!(format, TransferFormat::Dbf) && self.take_word("DELIMITED") {
                let mut quote = b'"';
                let mut separator = b',';
                if self.take_word("WITH") {
                    if self.take_word("BLANK") {
                        quote = 0;
                        separator = b' ';
                    } else if self.take(&Token::Pipe) {
                        quote = b'|';
                    } else if let Some(Token::Text(source) | Token::Word(source)) =
                        self.tokens.get(self.position)
                        && let [byte] = source.as_bytes()
                    {
                        quote = *byte;
                        self.position += 1;
                    } else {
                        return Err(Error::new(
                            self.line,
                            "expected a one-byte character delimiter or BLANK",
                        ));
                    }
                }
                if quote == separator || quote.is_ascii_control() && quote != 0 {
                    return Err(Error::new(self.line, "invalid character delimiter"));
                }
                format = TransferFormat::Delimited { quote, separator };
            } else {
                break;
            }
        }
        Ok(DatabaseCommand::Transfer {
            append,
            path,
            format,
            condition,
        })
    }

    fn expression_list(&mut self) -> Result<Vec<Expression>, Error> {
        let mut values = vec![self.expression(0, 0)?];
        while self.take(&Token::Comma) {
            values.push(self.expression(0, 0)?);
        }
        Ok(values)
    }

    fn record_scope(&mut self) -> Result<RecordScope, Error> {
        let mut scope = RecordScope::default();
        self.scope_clauses(&mut scope)?;
        Ok(scope)
    }

    fn scope_clauses(&mut self, scope: &mut RecordScope) -> Result<(), Error> {
        loop {
            if scope.condition.is_none() && self.take_word("FOR") {
                scope.condition = Some(self.expression(0, 0)?);
            } else if scope.stop.is_none() && self.take_word("WHILE") {
                scope.stop = Some(self.expression(0, 0)?);
            } else if matches!(scope.range, ScopeRange::Default) {
                scope.range = if self.take_word("REST") {
                    ScopeRange::Rest
                } else if self.take_word("NEXT") {
                    ScopeRange::Next(self.expression(0, 0)?)
                } else if self.take_word("RECORD") {
                    ScopeRange::Record(self.expression(0, 0)?)
                } else if self.take_word("ALL") {
                    ScopeRange::All
                } else {
                    break;
                };
            } else {
                break;
            }
        }
        Ok(())
    }

    fn filename(&mut self, clauses: &[&str]) -> Result<String, Error> {
        if let Some(Token::Text(path)) = self.tokens.get(self.position) {
            self.position += 1;
            if !path.is_empty() {
                return Ok((*path).to_owned());
            }
        } else {
            let mut path = String::new();
            while let Some(token) = self.tokens.get(self.position) {
                let part = match token {
                    Token::Word(word)
                        if path.is_empty()
                            || !clauses
                                .iter()
                                .any(|clause| word.eq_ignore_ascii_case(clause)) =>
                    {
                        (*word).to_owned()
                    }
                    Token::Integer(_, lexeme) | Token::Decimal(_, lexeme) => (*lexeme).to_owned(),
                    Token::Dot => ".".into(),
                    Token::Slash | Token::Backslash => "/".into(),
                    Token::Colon => ":".into(),
                    Token::Minus => "-".into(),
                    _ => break,
                };
                path.push_str(&part);
                self.position += 1;
            }
            if !path.is_empty() {
                return Ok(path);
            }
        }
        Err(Error::new(self.line, "expected a table or index filename"))
    }
}

pub(crate) fn parse_index_expression(source: &str, line: usize) -> Result<Expression, Error> {
    let tokens = tokenize(source, line)?;
    let mut cursor = Cursor {
        line,
        tokens: &tokens,
        position: 0,
    };
    let expression = cursor.expression(0, 0)?;
    cursor.finish()?;
    Ok(expression)
}

fn expression_source(tokens: &[Token<'_>]) -> String {
    tokens
        .iter()
        .map(token_source)
        .collect::<Vec<_>>()
        .join(" ")
}

fn token_source(token: &Token<'_>) -> String {
    match token {
        Token::Text(text) if text.contains('"') => format!("'{text}'"),
        Token::Text(text) => format!("\"{text}\""),
        Token::Word(word) => (*word).into(),
        Token::Integer(_, lexeme) | Token::Decimal(_, lexeme) => (*lexeme).into(),
        Token::Logical(true) => ".T.".into(),
        Token::Logical(false) => ".F.".into(),
        Token::Nil => "NIL".into(),
        Token::And => ".AND.".into(),
        Token::Or => ".OR.".into(),
        Token::Not => ".NOT.".into(),
        Token::Assign => ":=".into(),
        Token::Arrow => "->".into(),
        Token::Colon => ":".into(),
        Token::Brace => "{".into(),
        Token::EndBrace => "}".into(),
        Token::Pipe => "|".into(),
        Token::Bracket => "[".into(),
        Token::EndBracket => "]".into(),
        Token::Equal => "=".into(),
        Token::ExactEqual => "==".into(),
        Token::NotEqual => "<>".into(),
        Token::Less => "<".into(),
        Token::LessEqual => "<=".into(),
        Token::Greater => ">".into(),
        Token::GreaterEqual => ">=".into(),
        Token::Plus => "+".into(),
        Token::Minus => "-".into(),
        Token::Times => "*".into(),
        Token::Open => "(".into(),
        Token::Close => ")".into(),
        Token::Comma => ",".into(),
        _ => unreachable!("token outside a parsed expression"),
    }
}
