//! Shared token cursor and scope resolution for development-only files.
use crate::{
    CompilerError, Program,
    lexer::{Token, lex},
};
use rust_decimal::Decimal;
use serde_json::{Map, Value};
use std::ops::Range;

pub(crate) type ResultOf<T> = Result<T, CompilerError>;
pub(crate) struct Parser<'a> {
    source: &'a str,
    tokens: std::vec::IntoIter<(Token, Range<usize>)>,
}

impl<'a> Parser<'a> {
    pub(crate) fn line(&self, offset: usize) -> usize {
        self.source[..offset]
            .bytes()
            .filter(|b| *b == b'\n')
            .count()
            + 1
    }

    pub(crate) fn span(&self) -> Range<usize> {
        self.tokens
            .as_slice()
            .first()
            .map_or(self.source.len()..self.source.len(), |(_, s)| s.clone())
    }

    pub(crate) fn eat(&mut self, word: &str) -> bool {
        if &self.source[self.span()] == word {
            self.tokens.next();
            true
        } else {
            false
        }
    }

    pub(crate) fn expect(&mut self, word: &str) -> ResultOf<()> {
        if self.eat(word) {
            Ok(())
        } else {
            Err(CompilerError::located(
                format!("expected {word}"),
                self.span(),
            ))
        }
    }

    pub(crate) fn take(&mut self, kind: Token) -> ResultOf<&'a str> {
        let span = self.span();
        if self.tokens.next().is_some_and(|(t, _)| t == kind) {
            Ok(&self.source[span])
        } else {
            Err(CompilerError::located(format!("expected {kind:?}"), span))
        }
    }

    pub(crate) fn string(&mut self) -> ResultOf<String> {
        let span = self.span();
        serde_json::from_str(self.take(Token::String)?)
            .map_err(|_| CompilerError::located("invalid JSON string", span))
    }

    pub(crate) fn new(source: &'a str) -> Self {
        let mut tokens = lex(source).tokens;
        tokens.retain(|(kind, _)| !matches!(kind, Token::Newline | Token::Indent));
        Self {
            source,
            tokens: tokens.into_iter(),
        }
    }

    pub(crate) fn current(&self) -> &'a str {
        &self.source[self.span()]
    }
    pub(crate) fn finished(&self) -> bool {
        self.tokens.as_slice().is_empty()
    }
    pub(crate) fn column(&self, offset: usize) -> usize {
        self.source[..offset]
            .rsplit('\n')
            .next()
            .unwrap_or_default()
            .chars()
            .count()
            + 1
    }

    pub(crate) fn scope<'p>(&mut self, programs: &'p [Program]) -> ResultOf<&'p Program> {
        self.expect("namespace")?;
        let scope = self.span();
        let namespace = self.take(Token::Identifier)?;
        self.expect(";")?;
        self.expect("version")?;
        let quoted = self.take(Token::String)?;
        let version = &quoted[1..quoted.len() - 1];
        self.expect(";")?;
        programs
            .iter()
            .find(|p| p.namespace == namespace && p.version == version)
            .ok_or_else(|| CompilerError::located("unknown fixture namespace or version", scope))
    }
    pub(crate) fn object(
        &mut self,
        depth: usize,
        check: impl Fn(&str, &Value, Range<usize>) -> ResultOf<()>,
    ) -> ResultOf<Map<String, Value>> {
        self.expect("{")?;
        let mut object = Map::new();
        if !self.eat("}") {
            loop {
                let span = self.span();
                let key = if self.current().starts_with('"') {
                    self.string()?
                } else {
                    self.take(Token::Identifier)?.to_owned()
                };
                if object.contains_key(&key) {
                    return Err(CompilerError::located("duplicate fixture field", span));
                }
                self.expect(":")?;
                let value = self.literal(depth + 1)?;
                check(&key, &value, span)?;
                object.insert(key, value);
                if self.eat("}") {
                    break;
                }
                self.expect(",")?;
            }
        }
        Ok(object)
    }

    pub(crate) fn literal(&mut self, depth: usize) -> ResultOf<Value> {
        let span = self.span();
        if depth > 64 {
            return Err(CompilerError::located(
                "fixture literal nested too deeply",
                span,
            ));
        }
        match self.current() {
            "{" => Ok(Value::Object(self.object(depth, |_, _, _| Ok(()))?)),
            "[" => {
                self.expect("[")?;
                let mut values = Vec::new();
                if !self.eat("]") {
                    loop {
                        values.push(self.literal(depth + 1)?);
                        if self.eat("]") {
                            break;
                        }
                        self.expect(",")?;
                    }
                }
                Ok(Value::Array(values))
            }
            _ if self.eat("null") => Ok(Value::Null),
            _ if self.eat("true") => Ok(Value::Bool(true)),
            _ if self.eat("false") => Ok(Value::Bool(false)),
            s if s.starts_with('"') => Ok(Value::String(self.string()?)),
            _ => {
                let sign = if self.eat("-") { "-" } else { "" };
                let number = self.take(Token::Number)?;
                format!("{sign}{number}")
                    .parse()
                    .map(Value::Number)
                    .map_err(|_| CompilerError::located("invalid number", span))
            }
        }
    }
}

pub(crate) fn decimal(digits: &str) -> Option<Decimal> {
    if let Some((mantissa, _)) = digits.split_once(['e', 'E']) {
        // from_scientific otherwise rounds an over-precise mantissa first.
        Decimal::from_str_exact(mantissa).ok()?;
        Decimal::from_scientific(digits).ok()
    } else {
        Decimal::from_str_exact(digits).ok()
    }
}

pub(crate) fn file_contents(
    root: Option<&std::path::Path>,
    source: &std::path::Path,
    relative: &str,
    span: std::ops::Range<usize>,
) -> ResultOf<Vec<u8>> {
    use std::{fs::File, io::Read, path::Path};
    let invalid = || {
        CompilerError::located(
            "expected a readable project-contained fixture file",
            span.clone(),
        )
    };
    let root = root
        .and_then(|path| path.canonicalize().ok())
        .ok_or_else(invalid)?;
    if !Path::new(relative).is_relative() {
        return Err(invalid());
    }
    let file = source
        .with_file_name(relative)
        .canonicalize()
        .map_err(|_| invalid())?;
    if !file.starts_with(root) || !file.is_file() {
        return Err(invalid());
    }
    let mut bytes = Vec::new();
    let limit = blkit_core::inference::MAX_FILE_BYTES;
    File::open(file)
        .and_then(|f| f.take(limit as u64 + 1).read_to_end(&mut bytes))
        .map_err(|_| invalid())?;
    if bytes.len() > limit {
        return Err(CompilerError::located("fixture file too large", span));
    }
    Ok(bytes)
}

#[cfg(test)]
mod properties {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn scientific_literals_preserve_decimal_value(coefficient in any::<i64>(), scale in 0..=28u32) {
            let source = format!("{coefficient}e-{scale}");
            let mut parser = Parser::new(&source);
            let literal = parser.literal(0).unwrap();
            prop_assert!(parser.finished());
            let expected = Decimal::from_i128_with_scale(i128::from(coefficient), scale);
            prop_assert_eq!(decimal(&literal.to_string()), Some(expected));
        }

        #[test]
        fn excess_mantissa_precision_is_rejected(zeros in 28..60usize, digit in 1..=9u8) {
            let source = format!("0.{}{digit}e1", "0".repeat(zeros));
            prop_assert_eq!(decimal(&source), None);
        }
    }
}
