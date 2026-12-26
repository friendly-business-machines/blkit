use crate::{Program, Type, fixtures::decimal};
use rust_decimal::Decimal;
use serde_json::Value;
use std::collections::BTreeMap;

// Keep a decimal distinct from a numeric-looking string, including inside
// dictionaries. Typed Numbers cross the application boundary as strings.
pub(super) enum Literal {
    Scalar(Value),
    Number(Decimal),
    List(Vec<Self>),
    Record(BTreeMap<String, Self>),
    Dictionary(BTreeMap<String, Self>),
}

impl Literal {
    pub(super) fn fields(
        program: &Program,
        start: bool,
        fields: &[(String, Type)],
        value: &Value,
    ) -> Option<Self> {
        let obj = value.as_object()?;
        if obj.len() != fields.len() {
            return None;
        }
        fields
            .iter()
            .map(|(key, ty)| Some((key.clone(), Self::typed(program, start, ty, obj.get(key)?)?)))
            .collect::<Option<_>>()
            .map(Self::Record)
    }

    pub(super) fn typed(program: &Program, start: bool, ty: &Type, value: &Value) -> Option<Self> {
        match ty {
            Type::Named(n) => match n.as_str() {
                "Bool" if value.is_boolean() => Some(Self::Scalar(value.clone())),
                "String" if value.is_string() => Some(Self::Scalar(value.clone())),
                "Number" => decimal(&value.as_number()?.to_string()).map(Self::Number),
                "Dictionary" => {
                    value.as_object()?;
                    if start {
                        blkit_core::dictionary::reject_null(value).ok()?;
                    }
                    Self::dynamic(value)
                }
                _ => Self::fields(
                    program,
                    start,
                    &program.records.iter().find(|r| r.name == *n)?.fields,
                    value,
                ),
            },
            Type::Generic(n, inner) if n == "Nullable" => {
                if value.is_null() {
                    Some(Self::Scalar(Value::Null))
                } else {
                    Self::typed(program, start, inner, value)
                }
            }
            Type::Generic(n, inner) if n == "List" => value
                .as_array()?
                .iter()
                .map(|v| Self::typed(program, start, inner, v))
                .collect::<Option<_>>()
                .map(Self::List),
            Type::Generic(n, inner) if n == "Dictionary" => value
                .as_object()?
                .iter()
                .map(|(k, v)| Some((k.clone(), Self::typed(program, start, inner, v)?)))
                .collect::<Option<_>>()
                .map(Self::Dictionary),
            Type::Generic(n, inner) if n == "DictionaryEntry" => Self::fields(
                program,
                start,
                &[
                    ("key".into(), Type::Named("String".into())),
                    ("value".into(), *inner.clone()),
                ],
                value,
            ),
            _ => None,
        }
    }

    fn dynamic(value: &Value) -> Option<Self> {
        match value {
            Value::Array(items) => items
                .iter()
                .map(Self::dynamic)
                .collect::<Option<_>>()
                .map(Self::List),
            Value::Object(obj) => obj
                .iter()
                .map(|(k, v)| Some((k.clone(), Self::dynamic(v)?)))
                .collect::<Option<_>>()
                .map(Self::Dictionary),
            Value::Number(n) => decimal(&n.to_string()).map(|_| Self::Scalar(value.clone())),
            _ => Some(Self::Scalar(value.clone())),
        }
    }

    pub(super) fn wire(self) -> Value {
        match self {
            Self::Scalar(v) => v,
            Self::Number(d) => Value::String(d.to_string()),
            Self::List(items) => Value::Array(items.into_iter().map(Self::wire).collect()),
            Self::Record(obj) | Self::Dictionary(obj) => {
                Value::Object(obj.into_iter().map(|(k, v)| (k, v.wire())).collect())
            }
        }
    }

    // Report only schema fields and indices. Dynamic keys can be business data.
    pub(super) fn difference(&self, actual: &Value, path: &str) -> Option<String> {
        let same = match (self, actual) {
            (Self::Scalar(Value::Number(want)), Value::Number(got)) => {
                decimal(&want.to_string()) == decimal(&got.to_string())
            }
            (Self::Scalar(want), got) => want == got,
            (Self::Number(want), Value::String(got)) => decimal(got) == Some(*want),
            (Self::List(want), Value::Array(got)) if want.len() == got.len() => {
                return want
                    .iter()
                    .zip(got)
                    .enumerate()
                    .find_map(|(i, (w, g))| w.difference(g, &format!("{path}[{i}]")));
            }
            (Self::Record(want) | Self::Dictionary(want), Value::Object(got)) => {
                for (i, (key, v)) in want.iter().enumerate() {
                    let field = if matches!(self, Self::Record(_)) {
                        format!("{path}.{key}")
                    } else {
                        format!("{path}[entry {i}]")
                    };
                    let Some(item) = got.get(key) else {
                        return Some(field);
                    };
                    if let Some(diff) = v.difference(item, &field) {
                        return Some(diff);
                    }
                }
                want.len() == got.len()
            }
            _ => false,
        };
        (!same).then(|| path.to_string())
    }
}
