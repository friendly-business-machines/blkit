use std::{
    collections::{BTreeMap, HashMap},
    time::Duration,
};

use crate::compiled_scope::Definitions;
pub use crate::compiled_scope::{Executable, IntoExecutables};
use crate::evaluation::{AsyncEvaluate, Cancel, Evaluate};
use crate::temporal::{Calendar, CalendarEntry, DTDuration, Date, DateTime, Time, YMDuration};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The expected kind and owner of a payload in a saved activation.
#[derive(Debug)]
pub enum Payload<'a> {
    Start(&'a str),
    Output(&'a str),
    Item(&'a str),
    Branch(&'a str, Option<&'a str>),
    End(&'a str),
}

/// Operations on a compiled declaration scope. The scheduler tracks control
/// flow, while generated code owns all port types and field access.
pub trait GraphData: Send + Sync + 'static {
    type Value: Clone + Send + Sync + Serialize + serde::de::DeserializeOwned;
    type Fields: Default + Clone + Send + Sync + Serialize + serde::de::DeserializeOwned;

    fn restore_fields(fields: &mut Self::Fields) -> Result<(), String>;
    fn restore_value(expected: Payload<'_>, value: &mut Self::Value) -> Result<(), String>;
    fn put(fields: &mut Self::Fields, node: &str, value: Self::Value) -> Result<(), String>;
    fn clear(fields: &mut Self::Fields, node: &str);
    fn intersect(fields: &mut Self::Fields, other: &Self::Fields);
    fn join(
        node: &str,
        kind: &str,
        branches: Vec<(Option<&str>, Self::Value)>,
    ) -> Result<Self::Value, String>;
    fn batch(node: &str, items: Vec<Self::Value>) -> Result<Self::Value, String>;
    fn child_result(node: &str, value: Self::Value) -> Result<Self::Value, String>;
    fn result(value: &Self::Value) -> Result<Value, String>;
}

pub type GraphCheckpoint = Checkpoint<Value, HashMap<String, Value>>;
pub type LiveState<D> = Checkpoint<<D as GraphData>::Value, <D as GraphData>::Fields>;

pub struct GraphDefinition<D: GraphData> {
    pub namespace: &'static str,
    pub version: &'static str,
    pub name: &'static str,
    pub retry: Option<crate::RetryPolicy>,
    pub deadline: Option<crate::DeadlinePolicy>,
    pub decode_input: Box<dyn Fn(Value) -> Result<D::Value, String> + Send + Sync>,
    pub nodes: Vec<GraphNode<D>>,
    pub links: Vec<GraphLink<D>>,
}

pub struct GraphNode<D: GraphData> {
    pub name: &'static str,
    pub kind: GraphNodeKind<D>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RequestType {
    Named(String),
    List(Box<RequestType>),
    Dictionary(Box<RequestType>),
    DictionaryEntry(Box<RequestType>),
    Nullable(Box<RequestType>),
    Table(Vec<(String, RequestType)>),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestSchema {
    pub ports: BTreeMap<String, RequestType>,
    pub records: BTreeMap<String, BTreeMap<String, RequestType>>,
    pub enums: BTreeMap<String, Vec<String>>,
}

impl RequestSchema {
    pub fn validate_response(&self, response: &Value) -> Result<(), String> {
        if let Some(name) = self.records.keys().chain(self.enums.keys()).find(|name| {
            matches!(
                name.as_str(),
                "Bool"
                    | "String"
                    | "Number"
                    | "Date"
                    | "Time"
                    | "DateTime"
                    | "DTDuration"
                    | "YMDuration"
                    | "Calendar"
                    | "CalendarEntry"
                    | "List"
                    | "Dictionary"
                    | "DictionaryEntry"
                    | "Table"
                    | "Value"
            ) || self.records.contains_key(*name) && self.enums.contains_key(*name)
        }) {
            return Err(format!("invalid response schema type: {name}"));
        }
        self.validate_fields(&self.ports, response, "response", false)
    }

    fn validate_fields(
        &self,
        fields: &BTreeMap<String, RequestType>,
        value: &Value,
        path: &str,
        table_cell: bool,
    ) -> Result<(), String> {
        let object = value
            .as_object()
            .ok_or_else(|| format!("{path} must be an object"))?;
        for name in object.keys() {
            if !fields.contains_key(name) {
                return Err(format!("unexpected field {path}.{name}"));
            }
        }
        for (name, ty) in fields {
            let field = object
                .get(name)
                .ok_or_else(|| format!("missing field {path}.{name}"))?;
            self.validate_type(ty, field, &format!("{path}.{name}"), table_cell)?;
        }
        Ok(())
    }

    fn validate_type(
        &self,
        ty: &RequestType,
        value: &Value,
        path: &str,
        table_cell: bool,
    ) -> Result<(), String> {
        let invalid = |error: String| format!("invalid {path}: {error}");
        match ty {
            RequestType::Named(name) => {
                if let Some(fields) = self.records.get(name) {
                    return self.validate_fields(fields, value, path, table_cell);
                }
                if let Some(variants) = self.enums.get(name) {
                    return if value
                        .as_str()
                        .is_some_and(|text| variants.iter().any(|v| v == text))
                    {
                        Ok(())
                    } else {
                        Err(invalid(format!("expected {name} variant")))
                    };
                }
                if name == "Number" && table_cell {
                    let number = value
                        .as_number()
                        .ok_or_else(|| invalid("expected Number".into()))?;
                    return Decimal::from_str_exact(&number.to_string())
                        .map(|_| ())
                        .map_err(|error| invalid(error.to_string()));
                }
                let result = match name.as_str() {
                    "Bool" => serde_json::from_value::<bool>(value.clone()).map(|_| ()),
                    "String" => serde_json::from_value::<String>(value.clone()).map(|_| ()),
                    "Number" => serde_json::from_value::<Decimal>(value.clone()).map(|_| ()),
                    "Date" => serde_json::from_value::<Date>(value.clone()).map(|_| ()),
                    "Time" => serde_json::from_value::<Time>(value.clone()).map(|_| ()),
                    "DateTime" => serde_json::from_value::<DateTime>(value.clone()).map(|_| ()),
                    "DTDuration" => serde_json::from_value::<DTDuration>(value.clone()).map(|_| ()),
                    "YMDuration" => serde_json::from_value::<YMDuration>(value.clone()).map(|_| ()),
                    "Calendar" => serde_json::from_value::<Calendar>(value.clone()).map(|_| ()),
                    "CalendarEntry" => {
                        serde_json::from_value::<CalendarEntry>(value.clone()).map(|_| ())
                    }
                    "Table" => serde_json::from_value::<crate::Table>(value.clone()).map(|_| ()),
                    "Dictionary" => {
                        serde_json::from_value::<BTreeMap<String, Value>>(value.clone()).map(|_| ())
                    }
                    "Value" if table_cell && value.is_null() => {
                        return Err(invalid("expected a non-null Value".into()));
                    }
                    "Value" => return Ok(()),
                    _ => return Err(invalid(format!("unknown type {name}"))),
                };
                result.map_err(|e| invalid(e.to_string()))
            }
            RequestType::Nullable(inner) => {
                if value.is_null() {
                    Ok(())
                } else {
                    self.validate_type(inner, value, path, table_cell)
                }
            }
            RequestType::List(inner) => {
                let items = value
                    .as_array()
                    .ok_or_else(|| invalid("expected list".into()))?;
                for (index, item) in items.iter().enumerate() {
                    self.validate_type(inner, item, &format!("{path}[{index}]"), table_cell)?;
                }
                Ok(())
            }
            RequestType::Dictionary(inner) => {
                let entries = value
                    .as_object()
                    .ok_or_else(|| invalid("expected dictionary".into()))?;
                for (key, item) in entries {
                    self.validate_type(inner, item, &format!("{path}.{key}"), table_cell)?;
                }
                Ok(())
            }
            RequestType::DictionaryEntry(inner) => {
                let entry = value
                    .as_object()
                    .ok_or_else(|| invalid("expected dictionary entry".into()))?;
                if entry.len() != 2
                    || !entry.get("key").is_some_and(Value::is_string)
                    || !entry.contains_key("value")
                {
                    return Err(invalid("expected exactly a string key and a value".into()));
                }
                self.validate_type(inner, &entry["value"], &format!("{path}.value"), table_cell)
            }
            RequestType::Table(fields) => {
                serde_json::from_value::<crate::Table>(value.clone())
                    .map_err(|error| invalid(error.to_string()))?;
                let columns = value["columns"]
                    .as_array()
                    .ok_or_else(|| invalid("missing table columns".into()))?;
                if columns.len() != fields.len()
                    || !columns
                        .iter()
                        .zip(fields)
                        .all(|(column, (name, _))| column.as_str() == Some(name))
                {
                    return Err(invalid(
                        "table columns do not match declared row schema".into(),
                    ));
                }
                let row_fields = fields.iter().cloned().collect();
                for (index, row) in value["rows"]
                    .as_array()
                    .ok_or_else(|| invalid("missing table rows".into()))?
                    .iter()
                    .enumerate()
                {
                    self.validate_fields(&row_fields, row, &format!("{path}.rows[{index}]"), true)?;
                }
                Ok(())
            }
        }
    }

    // Native cells already have types. Going through JSON here would erase enum
    // identity and turn e.g. a date into a string before we could check it.
    pub(crate) fn check_native_table(
        &self,
        table: &crate::Table,
        fields: &[(String, RequestType)],
    ) -> Result<(), String> {
        if table
            .columns()
            .iter()
            .ne(fields.iter().map(|(name, _)| name))
        {
            return Err("table columns do not match declared row schema".into());
        }
        // Selection can retain a concrete column type even when it leaves
        // no rows or only nulls. Do not accept a conflicting declaration.
        for ((name, ty), kind) in fields.iter().zip(table.column_types()) {
            if let Some(kind) = kind
                && !self.column_matches(ty, kind)
            {
                return Err(format!(
                    "invalid table column {name}: expected {ty:?}, got {kind:?}"
                ));
            }
        }
        for (index, row) in table.rows().iter().enumerate() {
            for (cell, (name, ty)) in row.iter().zip(fields) {
                if !self.native_cell_matches(ty, cell.as_ref().unwrap_or(&crate::Cell::Null)) {
                    return Err(format!(
                        "invalid table.rows[{index}].{name}: expected {ty:?}"
                    ));
                }
            }
        }
        Ok(())
    }

    fn column_matches(&self, ty: &RequestType, kind: &crate::CellType) -> bool {
        use crate::CellType;
        match ty {
            RequestType::Nullable(inner) => self.column_matches(inner, kind),
            RequestType::List(inner) => matches!(kind, CellType::List(element)
                if element.as_ref().as_ref().is_none_or(|e| self.column_matches(inner, e))),
            RequestType::Dictionary(_) | RequestType::DictionaryEntry(_) => {
                matches!(kind, CellType::Dictionary)
            }
            RequestType::Table(_) => matches!(kind, CellType::Table),
            RequestType::Named(name) => match name.as_str() {
                "Bool" => *kind == CellType::Bool,
                "Number" => *kind == CellType::Number,
                "String" => *kind == CellType::String,
                "Date" => *kind == CellType::Date,
                "Time" => *kind == CellType::Time,
                "DateTime" => *kind == CellType::DateTime,
                "DTDuration" => *kind == CellType::DTDuration,
                "YMDuration" => *kind == CellType::YMDuration,
                "Calendar" => *kind == CellType::Calendar,
                "CalendarEntry" => *kind == CellType::CalendarEntry,
                "Dictionary" => *kind == CellType::Dictionary,
                "Value" => *kind != CellType::Null,
                _ if self.records.contains_key(name) => *kind == CellType::Dictionary,
                _ => {
                    matches!(kind, CellType::Enum(actual) if actual == name && self.enums.contains_key(name))
                }
            },
        }
    }

    fn native_cell_matches(&self, ty: &RequestType, cell: &crate::Cell) -> bool {
        use crate::Cell;
        match (ty, cell) {
            (RequestType::Nullable(inner), cell) => {
                *cell == Cell::Null || self.native_cell_matches(inner, cell)
            }
            (RequestType::Named(name), cell) if name == "Value" => *cell != Cell::Null,
            (RequestType::Named(name), Cell::Enum { kind, variant }) => {
                name == kind
                    && self
                        .enums
                        .get(name)
                        .is_some_and(|variants| variants.contains(variant))
            }
            (RequestType::Named(name), Cell::Dictionary(values)) => {
                name == "Dictionary"
                    || self.records.get(name).is_some_and(|fields| {
                        fields.len() == values.len()
                            && fields.iter().all(|(field, ty)| {
                                values
                                    .get(field)
                                    .is_some_and(|item| self.native_cell_matches(ty, item))
                            })
                    })
            }
            (RequestType::Named(_), cell) => cell
                .cell_type()
                .is_ok_and(|kind| self.column_matches(ty, &kind)),
            (RequestType::List(inner), Cell::List(items)) => items
                .iter()
                .all(|item| self.native_cell_matches(inner, item)),
            (RequestType::Dictionary(inner), Cell::Dictionary(items)) => items
                .values()
                .all(|item| self.native_cell_matches(inner, item)),
            (RequestType::DictionaryEntry(inner), Cell::Dictionary(items)) => {
                items.len() == 2
                    && matches!(items.get("key"), Some(Cell::String(_)))
                    && items
                        .get("value")
                        .is_some_and(|item| self.native_cell_matches(inner, item))
            }
            (RequestType::Table(fields), Cell::Table(table)) => {
                self.check_native_table(table, fields).is_ok()
            }
            _ => false,
        }
    }

    /// Validate a declared table port and restore the declared temporal and enum cell types.
    pub fn decode_table_port(
        &self,
        value: &crate::Table,
        port: &str,
    ) -> Result<crate::Table, String> {
        let ty = self.ports.get(port).ok_or("unknown table port")?;
        let RequestType::Table(fields) = ty else {
            return Err("port is not a Table<Row>".into());
        };
        self.decode_table(value, fields)
    }

    fn decode_table(
        &self,
        value: &crate::Table,
        fields: &[(String, RequestType)],
    ) -> Result<crate::Table, String> {
        self.validate_type(
            &RequestType::Table(fields.to_vec()),
            &serde_json::to_value(value).map_err(|error| error.to_string())?,
            "table",
            false,
        )?;
        let rows = value
            .rows()
            .iter()
            .map(|row| {
                row.iter()
                    .zip(fields)
                    .map(|(cell, (_, ty))| {
                        cell.as_ref()
                            .map(|cell| self.decode_cell(ty, cell))
                            .transpose()
                    })
                    .collect::<Result<Vec<_>, String>>()
            })
            .collect::<Result<Vec<_>, String>>()?;
        crate::Table::from_optional(value.columns().to_vec(), rows)
    }

    fn decode_cell(&self, ty: &RequestType, cell: &crate::Cell) -> Result<crate::Cell, String> {
        use crate::Cell;
        let invalid = || format!("invalid declared table cell: {cell:?}");
        match ty {
            RequestType::Nullable(inner) if *cell == Cell::Null => Ok(Cell::Null),
            RequestType::Nullable(inner) => self.decode_cell(inner, cell),
            RequestType::Named(name) => {
                if let Some(fields) = self.records.get(name) {
                    let Cell::Dictionary(values) = cell else {
                        return Err(invalid());
                    };
                    return values
                        .iter()
                        .map(|(key, value)| {
                            Ok((
                                key.clone(),
                                self.decode_cell(fields.get(key).ok_or_else(invalid)?, value)?,
                            ))
                        })
                        .collect::<Result<BTreeMap<_, _>, String>>()
                        .map(Cell::Dictionary);
                }
                if self.enums.contains_key(name) {
                    return match cell {
                        Cell::String(variant) => Ok(Cell::Enum {
                            kind: name.clone(),
                            variant: variant.clone(),
                        }),
                        Cell::Enum { kind, .. } if kind == name => Ok(cell.clone()),
                        _ => Err(invalid()),
                    };
                }
                let json = serde_json::to_value(cell).map_err(|error| error.to_string())?;
                match name.as_str() {
                    "Date" => serde_json::from_value::<Date>(json).map(Cell::Date),
                    "Time" => serde_json::from_value::<Time>(json).map(Cell::Time),
                    "DateTime" => serde_json::from_value::<DateTime>(json).map(Cell::DateTime),
                    "DTDuration" => {
                        serde_json::from_value::<DTDuration>(json).map(Cell::DTDuration)
                    }
                    "YMDuration" => {
                        serde_json::from_value::<YMDuration>(json).map(Cell::YMDuration)
                    }
                    "Calendar" => serde_json::from_value::<Calendar>(json).map(Cell::Calendar),
                    "CalendarEntry" => {
                        serde_json::from_value::<CalendarEntry>(json).map(Cell::CalendarEntry)
                    }
                    _ => return Ok(cell.clone()),
                }
                .map_err(|error| error.to_string())
            }
            RequestType::List(inner) => {
                let Cell::List(values) = cell else {
                    return Err(invalid());
                };
                values
                    .iter()
                    .map(|item| self.decode_cell(inner, item))
                    .collect::<Result<Vec<_>, _>>()
                    .map(Cell::List)
            }
            RequestType::Dictionary(inner) => {
                let Cell::Dictionary(values) = cell else {
                    return Err(invalid());
                };
                values
                    .iter()
                    .map(|(key, item)| Ok((key.clone(), self.decode_cell(inner, item)?)))
                    .collect::<Result<BTreeMap<_, _>, String>>()
                    .map(Cell::Dictionary)
            }
            RequestType::Table(fields) => {
                let table: crate::Table = serde_json::from_value(
                    serde_json::to_value(cell).map_err(|error| error.to_string())?,
                )
                .map_err(|error| error.to_string())?;
                self.decode_table(&table, fields)
                    .map(|table| Cell::Table(Box::new(table)))
            }
            RequestType::DictionaryEntry(inner) => {
                let Cell::Dictionary(entry) = cell else {
                    return Err(invalid());
                };
                let key = entry.get("key").ok_or_else(invalid)?.clone();
                let value = self.decode_cell(inner, entry.get("value").ok_or_else(invalid)?)?;
                Ok(Cell::Dictionary(
                    [("key".into(), key), ("value".into(), value)].into(),
                ))
            }
        }
    }
}

pub struct LoopPolicy<D: GraphData> {
    pub condition: Evaluate<D, bool>,
    pub initial: Option<Evaluate<D>>,
    pub before: bool,
    pub max_iterations: Option<u32>,
    pub max_duration: Option<Duration>,
}

pub enum GraphNodeKind<D: GraphData> {
    Start,
    Subprocess {
        process: &'static str,
        input: Evaluate<D>,
    },
    Task(Evaluate<D>),
    AsyncTask(AsyncEvaluate<D>),
    MultiInstance {
        task: Evaluate<D>,
        items: Evaluate<D, Vec<D::Value>>,
        parallel: bool,
    },
    AsyncMultiInstance {
        task: AsyncEvaluate<D>,
        items: Evaluate<D, Vec<D::Value>>,
        parallel: bool,
    },
    TaskLoop(Evaluate<D>, LoopPolicy<D>),
    AsyncTaskLoop(AsyncEvaluate<D>, LoopPolicy<D>),
    TaskWithCancel(Evaluate<D>, Cancel),
    PauseFor(Duration),
    PauseUntil(Evaluate<D, i64>),
    InputRequest {
        prompt: &'static str,
        schema: RequestSchema,
        decode_response: Box<dyn Fn(Value) -> Result<D::Value, String> + Send + Sync>,
    },
    Split(&'static str),
    Join {
        kind: &'static str,
        split: &'static str,
    },
    End,
    Error,
    Cancel,
    Terminate,
}

pub struct GraphLink<D: GraphData> {
    pub source: &'static str,
    pub target: &'static str,
    pub value: Option<Evaluate<D>>,
    pub condition: Option<Evaluate<D, bool>>,
    pub fallback: bool,
    pub label: Option<&'static str>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(bound(deserialize = "V: Deserialize<'de>, F: Deserialize<'de> + Default"))]
struct Activation<V, F> {
    node: String,
    path: Vec<(String, usize)>,
    #[serde(default)]
    id: u64,
    #[serde(default)]
    values: F,
    #[serde(default)]
    generations: Vec<u64>,
    #[serde(default)]
    iterations: u32,
    #[serde(default)]
    started_at_ms: i64,
    #[serde(default)]
    batch_id: Option<u64>,
    #[serde(default)]
    item_index: Option<usize>,
    #[serde(default)]
    item: Option<V>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(bound(deserialize = "V: Deserialize<'de>, F: Deserialize<'de> + Default"))]
struct WaitActivation<V, F> {
    token: Activation<V, F>,
    at_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct InputRequest {
    pub id: String,
    pub prompt: String,
    pub schema: RequestSchema,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct RequestActivation {
    prompt: String,
    schema: RequestSchema,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(bound(deserialize = "V: Deserialize<'de>, F: Deserialize<'de> + Default"))]
struct MultiProgress<V, F> {
    node: String,
    path: Vec<(String, usize)>,
    generations: Vec<u64>,
    values: F,
    items: Vec<V>,
    results: Vec<Option<V>>,
    parallel: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum GraphTerminal {
    Error(String),
    Cancel(String),
    Terminate(String),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(bound(deserialize = "V: Deserialize<'de>, F: Deserialize<'de> + Default"))]
pub(crate) struct ChildActivation<V, F> {
    pub process: String,
    pub input: V,
    pub checkpoint: Box<Checkpoint<V, F>>,
    #[serde(default)]
    pub entered_at_ms: i64,
    #[serde(default)]
    pub first_claimed_at_ms: Option<i64>,
    #[serde(default)]
    pub attempt: u32,
    #[serde(default)]
    pub first_failure_at_ms: Option<i64>,
    #[serde(default)]
    pub next_eligible_at_ms: Option<i64>,
    #[serde(default)]
    pub deadline_at_ms: Option<i64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(bound(deserialize = "V: Deserialize<'de>, F: Deserialize<'de> + Default"))]
pub struct Checkpoint<V, F> {
    #[serde(default)]
    version: u8,
    #[serde(default)]
    identity: Option<(String, String, String)>,
    #[serde(default)]
    next_activation_id: u64,
    ready: Vec<Activation<V, F>>,
    #[serde(default)]
    pending: Vec<Activation<V, F>>,
    #[serde(default)]
    waiting: Vec<WaitActivation<V, F>>,
    pub completed: F,
    pub selected: HashMap<String, Vec<usize>>,
    #[serde(default)]
    route_progress: HashMap<String, Vec<(usize, V, F)>>,
    // Committed history grows with visits. Consider per-generation compaction for long-lived cycles.
    #[serde(default)]
    history: HashMap<u64, (String, V)>,
    #[serde(default)]
    multi: HashMap<u64, MultiProgress<V, F>>,
    #[serde(default)]
    pub(crate) children: HashMap<u64, ChildActivation<V, F>>,
    #[serde(default)]
    requests: BTreeMap<u64, RequestActivation>,
    pub outcome: Option<V>,
    pub terminal: Option<GraphTerminal>,
}

impl<V, F: Default> Default for Checkpoint<V, F> {
    fn default() -> Self {
        Self {
            version: 3,
            identity: None,
            next_activation_id: 1,
            ready: Vec::new(),
            pending: Vec::new(),
            waiting: Vec::new(),
            completed: F::default(),
            selected: HashMap::new(),
            route_progress: HashMap::new(),
            history: HashMap::new(),
            multi: HashMap::new(),
            children: HashMap::new(),
            requests: BTreeMap::new(),
            outcome: None,
            terminal: None,
        }
    }
}

impl<V: Serialize, F: Serialize> Checkpoint<V, F> {
    pub fn snapshot(&self) -> Result<GraphCheckpoint, String> {
        serde_json::to_value(self)
            .and_then(serde_json::from_value)
            .map_err(|e| format!("checkpoint encoding: {e}"))
    }
}

impl<V, F> Checkpoint<V, F> {
    #[cfg(all(feature = "worker", feature = "local-persistence"))]
    pub(crate) fn initial_wait(&self) -> Option<i64> {
        if self.ready.is_empty() && self.pending.is_empty() {
            self.waiting.iter().map(|w| w.at_ms).min()
        } else {
            None
        }
    }

    pub fn requests(&self) -> Vec<InputRequest> {
        if self.outcome.is_some() || self.terminal.is_some() {
            return Vec::new();
        }
        let mut requests: Vec<_> = self
            .requests
            .iter()
            .map(|(id, request)| InputRequest {
                id: id.to_string(),
                prompt: request.prompt.clone(),
                schema: request.schema.clone(),
            })
            .collect();
        let mut children: Vec<_> = self.children.iter().collect();
        children.sort_by_key(|(id, _)| *id);
        for (id, child) in children {
            requests.extend(child.checkpoint.requests().into_iter().map(|mut request| {
                request.id = format!("{id}/{}", request.id);
                request
            }));
        }
        requests
    }

    pub fn ensure_supported(&self) -> Result<(), String> {
        if self.version != 3 {
            return Err(format!("unsupported checkpoint version: {}", self.version));
        }
        for child in self.children.values() {
            child.checkpoint.ensure_supported()?;
        }
        Ok(())
    }
}

impl<D: GraphData> GraphDefinition<D> {
    fn identity(&self) -> (String, String, String) {
        (self.namespace.into(), self.version.into(), self.name.into())
    }

    fn check_identity<V, F>(&self, state: &Checkpoint<V, F>) -> Result<(), String> {
        state.ensure_supported()?;
        if !matches!(&state.identity, Some((namespace, version, name))
            if namespace == self.namespace && version == self.version && name == self.name)
        {
            return Err(format!("checkpoint process mismatch for {}", self.name));
        }
        Ok(())
    }

    pub fn restore(&self, snapshot: &GraphCheckpoint) -> Result<LiveState<D>, String> {
        self.restore_in(snapshot, &Definitions::new())
    }

    pub(crate) fn restore_in(
        &self,
        snapshot: &GraphCheckpoint,
        definitions: &Definitions<D>,
    ) -> Result<LiveState<D>, String> {
        self.check_identity(snapshot)?;
        let encoded = serde_json::to_value(snapshot)
            .map_err(|e| format!("checkpoint for {}: {e}", self.name))?;
        let mut live: LiveState<D> = serde_path_to_error::deserialize(encoded)
            .map_err(|e| format!("checkpoint for {}: {e}", self.name))?;
        self.restore_activations(&mut live, definitions)
            .map_err(|e| format!("checkpoint for {}: {e}", self.name))?;
        Ok(live)
    }

    fn branch(&self, split: &str, index: usize) -> Result<&GraphLink<D>, String> {
        self.links
            .get(index)
            .filter(|link| link.source == split)
            .ok_or_else(|| format!("invalid branch {index} for split {split}"))
    }

    // Deserialization restores declared table cell types. The compiled scope
    // also checks the owner of each tagged payload.
    fn restore_activations(
        &self,
        state: &mut LiveState<D>,
        definitions: &Definitions<D>,
    ) -> Result<(), String> {
        D::restore_fields(&mut state.completed)?;
        for (key, selected) in &state.selected {
            let (split, _) = key.split_once('#').ok_or("missing split generation")?;
            if !self
                .nodes
                .iter()
                .any(|node| node.name == split && matches!(node.kind, GraphNodeKind::Split(_)))
                || selected.is_empty()
                || !selected.windows(2).all(|pair| pair[0] < pair[1])
            {
                return Err(format!("invalid selection for split {key}"));
            }
            for &index in selected {
                self.branch(split, index)?;
            }
        }
        let check_path = |path: &[(String, usize)], generations: &[u64]| {
            if path.len() != generations.len()
                || path
                    .iter()
                    .zip(generations)
                    .any(|((split, index), generation)| {
                        !state
                            .selected
                            .get(&format!("{split}#{generation}"))
                            .is_some_and(|selected| selected.contains(index))
                    })
            {
                return Err("invalid branch path".to_string());
            }
            Ok(())
        };
        let mut active_items = std::collections::HashSet::new();
        for token in state
            .ready
            .iter_mut()
            .chain(&mut state.pending)
            .chain(state.waiting.iter_mut().map(|wait| &mut wait.token))
        {
            let context = |e: String| format!("activation {} ({}): {e}", token.id, token.node);
            check_path(&token.path, &token.generations).map_err(context)?;
            D::restore_fields(&mut token.values).map_err(context)?;
            match (&mut token.item, token.batch_id, token.item_index) {
                (Some(value), Some(id), Some(index)) => {
                    if !state.multi.get(&id).is_some_and(|batch| {
                        batch.node == token.node && matches!(batch.results.get(index), Some(None))
                    }) || !active_items.insert((id, index))
                    {
                        return Err(context("invalid batch reference".into()));
                    }
                    D::restore_value(Payload::Item(&token.node), value).map_err(context)?;
                }
                (None, None, None) => {}
                _ => return Err(context("invalid batch item".into())),
            }
        }
        for (id, (node, value)) in &mut state.history {
            D::restore_value(Payload::Output(node), value)
                .map_err(|e| format!("committed activation {id} ({node}): {e}"))?;
        }
        for (join, parts) in &mut state.route_progress {
            let (name, generation) = join.split_once('#').ok_or("missing join generation")?;
            let Some(GraphNodeKind::Join { split, .. }) = self
                .nodes
                .iter()
                .find(|node| node.name == name)
                .map(|node| &node.kind)
            else {
                return Err(format!("unknown join {join}"));
            };
            let selected = state
                .selected
                .get(&format!("{split}#{generation}"))
                .ok_or("missing split generation")?;
            let mut seen = std::collections::HashSet::new();
            for (index, value, fields) in parts {
                if !selected.contains(index) || !seen.insert(*index) {
                    return Err(format!("unexpected branch {index} at join {join}"));
                }
                let label = self.branch(split, *index)?.label;
                D::restore_value(Payload::Branch(name, label), value)
                    .map_err(|e| format!("join {join}: {e}"))?;
                D::restore_fields(fields)?;
            }
        }
        for (id, batch) in &mut state.multi {
            if batch.items.len() != batch.results.len() {
                return Err(format!("batch {id}: mismatched item and result counts"));
            }
            check_path(&batch.path, &batch.generations)?;
            D::restore_fields(&mut batch.values)?;
            for item in &mut batch.items {
                D::restore_value(Payload::Item(&batch.node), item)
                    .map_err(|e| format!("batch {id}: {e}"))?;
            }
            for result in batch.results.iter_mut().flatten() {
                D::restore_value(Payload::Output(&batch.node), result)
                    .map_err(|e| format!("batch {id}: {e}"))?;
            }
        }
        for (id, child) in &mut state.children {
            let token = state.ready.iter().find(|token| token.id == *id);
            let node =
                token.and_then(|token| self.nodes.iter().find(|node| node.name == token.node));
            let Some(GraphNodeKind::Subprocess { process, .. }) = node.map(|node| &node.kind)
            else {
                return Err(format!("child activation {id}: expected ready subprocess"));
            };
            if child.process != *process {
                return Err(format!(
                    "child activation {id}: expected {process}, found {}",
                    child.process
                ));
            }
            let graph = definitions
                .get(&(
                    self.namespace.into(),
                    self.version.into(),
                    child.process.clone(),
                ))
                .ok_or_else(|| {
                    format!("child activation {id}: missing compiled subprocess {process}")
                })?;
            graph
                .check_identity(&child.checkpoint)
                .and_then(|()| D::restore_value(Payload::Start(process), &mut child.input))
                .and_then(|()| graph.restore_activations(&mut child.checkpoint, definitions))
                .map_err(|e| format!("child activation {id} ({process}): {e}"))?;
        }
        if let Some(value) = &mut state.outcome {
            D::restore_value(Payload::End(self.name), value)?;
        }
        Ok(())
    }

    pub fn child_processes(&self) -> impl Iterator<Item = &str> {
        self.nodes.iter().filter_map(|node| match &node.kind {
            GraphNodeKind::Subprocess { process, .. } => Some(*process),
            _ => None,
        })
    }

    pub fn checkpoint(&self, input: &Value) -> Result<LiveState<D>, String> {
        self.begin(&(self.decode_input)(input.clone())?)
    }

    pub(crate) fn begin(&self, input: &D::Value) -> Result<LiveState<D>, String> {
        let mut state = LiveState::<D> {
            identity: Some(self.identity()),
            ..Default::default()
        };
        let start = self
            .nodes
            .iter()
            .find(|node| matches!(node.kind, GraphNodeKind::Start))
            .ok_or("missing start")?;
        self.advance_with_budget(
            input,
            &mut state,
            start.name,
            Vec::new(),
            Vec::new(),
            D::Fields::default(),
            &mut 64,
        )?;
        Ok(state)
    }

    pub fn run(&self, input: &Value, state: &mut LiveState<D>) -> Result<Value, String> {
        let input = &(self.decode_input)(input.clone())?;
        self.check_identity(state)?;
        let deadline = self
            .deadline
            .as_ref()
            .map(|policy| {
                let millis =
                    i64::try_from(policy.duration.as_millis()).map_err(|_| "deadline overflow")?;
                crate::store::now_ms()
                    .checked_add(millis)
                    .ok_or("deadline overflow")
            })
            .transpose()?;
        let mut immediate_slices = 0usize;
        while state.outcome.is_none() {
            if deadline.is_some_and(|at| crate::store::now_ms() >= at) {
                state.terminal = Some(GraphTerminal::Error("timeout".into()));
            }
            self.check_loop_bounds(state, crate::store::now_ms())?;
            if let Some(terminal) = &state.terminal {
                return Err(format!("terminal event: {terminal:?}"));
            }
            if state.ready.is_empty() && self.has_pending(state) {
                immediate_slices += 1;
                if deadline.is_none()
                    && immediate_slices > self.nodes.len().saturating_mul(2).max(1)
                {
                    return Err("unbounded immediate graph cycle requires deadline".into());
                }
                self.resume_pending(input, state)?;
                continue;
            }
            let token = state
                .ready
                .first()
                .ok_or("graph has no active task or terminal")?;
            let name = token.node.clone();
            let id = token.id;
            let node = self
                .nodes
                .iter()
                .find(|node| node.name == name)
                .ok_or_else(|| format!("unknown task: {name}"))?;
            let call = match &node.kind {
                GraphNodeKind::Task(call)
                | GraphNodeKind::TaskWithCancel(call, _)
                | GraphNodeKind::TaskLoop(call, _) => call,
                GraphNodeKind::MultiInstance { task, .. } => task,
                GraphNodeKind::AsyncTask(_)
                | GraphNodeKind::AsyncMultiInstance { .. }
                | GraphNodeKind::AsyncTaskLoop(_, _) => {
                    return Err("async task requires async executor".into());
                }
                _ => return Err(format!("not a task: {name}")),
            };
            let output = call(
                self.activation_input(state, id, input)?,
                self.activation_values(state, id)?,
            )?;
            self.complete_activation(input, state, id, output)?;
            immediate_slices = 0;
        }
        if deadline.is_some_and(|at| crate::store::now_ms() >= at) {
            state.outcome = None;
            state.terminal = Some(GraphTerminal::Error("timeout".into()));
            return Err("terminal event: Error(\"timeout\")".into());
        }
        D::result(state.outcome.as_ref().unwrap())
    }

    fn activation(
        state: &mut LiveState<D>,
        name: &str,
        path: Vec<(String, usize)>,
        generations: Vec<u64>,
        values: D::Fields,
    ) -> Activation<D::Value, D::Fields> {
        let id = state.next_activation_id;
        state.next_activation_id += 1;
        Activation {
            node: name.into(),
            path,
            id,
            values,
            generations,
            iterations: 0,
            started_at_ms: 0,
            batch_id: None,
            item_index: None,
            item: None,
        }
    }

    fn loop_bound_reached(
        policy: &LoopPolicy<D>,
        token: &Activation<D::Value, D::Fields>,
        now_ms: i64,
    ) -> bool {
        policy
            .max_iterations
            .is_some_and(|limit| token.iterations >= limit)
            || policy.max_duration.is_some_and(|limit| {
                i64::try_from(limit.as_millis())
                    .is_ok_and(|ms| now_ms.saturating_sub(token.started_at_ms) >= ms)
            })
    }

    pub fn check_loop_bounds(&self, state: &mut LiveState<D>, now_ms: i64) -> Result<(), String> {
        self.check_identity(state)?;
        if state.terminal.is_some() || state.outcome.is_some() {
            return Ok(());
        }
        if state.ready.iter().any(|token| self.nodes.iter().any(|node| node.name == token.node && matches!(&node.kind, GraphNodeKind::TaskLoop(_, policy) | GraphNodeKind::AsyncTaskLoop(_, policy) if Self::loop_bound_reached(policy, token, now_ms)))) {
            state.terminal = Some(GraphTerminal::Error("task-iteration-limit".into()));
        }
        Ok(())
    }

    pub fn has_pending(&self, state: &LiveState<D>) -> bool {
        !state.pending.is_empty()
    }

    pub fn resume_pending(&self, input: &D::Value, state: &mut LiveState<D>) -> Result<(), String> {
        self.check_identity(state)?;
        let mut next = state.clone();
        let mut budget = 64;
        let mut deferred = Vec::new();
        for token in std::mem::take(&mut next.pending) {
            if budget == 0 || next.outcome.is_some() || next.terminal.is_some() {
                deferred.push(token);
                continue;
            }
            self.advance_with_budget(
                input,
                &mut next,
                &token.node,
                token.path,
                token.generations,
                token.values,
                &mut budget,
            )?;
        }
        deferred.append(&mut next.pending);
        next.pending = deferred;
        *state = next;
        Ok(())
    }

    pub fn ready_activations<'a>(&self, state: &'a LiveState<D>) -> Vec<(u64, &'a str)> {
        state
            .ready
            .iter()
            .map(|token| (token.id, token.node.as_str()))
            .collect()
    }

    #[cfg(feature = "worker")]
    pub(crate) fn activation_started_at(
        &self,
        state: &LiveState<D>,
        id: u64,
    ) -> Result<i64, String> {
        self.check_identity(state)?;
        state
            .ready
            .iter()
            .find(|token| token.id == id)
            .map(|token| token.started_at_ms)
            .ok_or("subprocess activation not ready".into())
    }

    pub fn activation_input<'a>(
        &self,
        state: &'a LiveState<D>,
        id: u64,
        input: &'a D::Value,
    ) -> Result<&'a D::Value, String> {
        self.check_identity(state)?;
        let token = state
            .ready
            .iter()
            .find(|token| token.id == id)
            .ok_or("task activation not ready")?;
        Ok(token.item.as_ref().unwrap_or(input))
    }

    pub fn activation_values<'a>(
        &self,
        state: &'a LiveState<D>,
        id: u64,
    ) -> Result<&'a D::Fields, String> {
        let token = state
            .ready
            .iter()
            .find(|token| token.id == id)
            .ok_or("task activation not ready")?;
        self.check_identity(state)?;
        Ok(&token.values)
    }

    pub fn waiting_until(&self, state: &LiveState<D>) -> Option<i64> {
        state.waiting.iter().map(|wait| wait.at_ms).min()
    }

    pub fn resume_due(
        &self,
        input: &D::Value,
        state: &mut LiveState<D>,
        at_ms: i64,
    ) -> Result<(), String> {
        self.check_identity(state)?;
        if state.outcome.is_some() || state.terminal.is_some() {
            return Ok(());
        }
        let mut next = state.clone();
        let mut future = Vec::new();
        let waiting = std::mem::take(&mut next.waiting);
        for wait in waiting {
            if wait.at_ms <= at_ms {
                self.advance(
                    input,
                    &mut next,
                    &wait.token.node,
                    wait.token.path,
                    wait.token.generations,
                    wait.token.values,
                )?;
            } else {
                future.push(wait);
            }
        }
        next.waiting.extend(future);
        *state = next;
        Ok(())
    }

    pub fn ready<'a>(&self, state: &'a LiveState<D>) -> Vec<&'a str> {
        state
            .ready
            .iter()
            .map(|token| token.node.as_str())
            .collect()
    }

    pub fn complete(
        &self,
        input: &D::Value,
        state: &mut LiveState<D>,
        name: &str,
        value: D::Value,
    ) -> Result<(), String> {
        self.check_identity(state)?;
        let id = state
            .ready
            .iter()
            .find(|token| token.node == name)
            .ok_or_else(|| format!("task not ready: {name}"))?
            .id;
        self.complete_activation(input, state, id, value)
    }

    #[cfg(feature = "worker")]
    pub(crate) fn complete_subprocess_terminal(
        &self,
        input: &D::Value,
        state: &mut LiveState<D>,
        id: u64,
        terminal: GraphTerminal,
    ) -> Result<(), String> {
        self.check_identity(state)?;
        let mut next = state.clone();
        let index = next
            .ready
            .iter()
            .position(|token| token.id == id)
            .ok_or("subprocess activation not ready")?;
        let mut token = next.ready.remove(index);
        next.children.remove(&id);
        D::clear(&mut token.values, &token.node);
        let outcome = match &terminal {
            GraphTerminal::Error(_) => "error",
            GraphTerminal::Cancel(_) => "cancel",
            GraphTerminal::Terminate(_) => "terminate",
        };
        if let Some(link) = self
            .links
            .iter()
            .find(|link| link.source == token.node && link.label == Some(outcome))
        {
            self.enter(
                input,
                &mut next,
                link,
                token.path,
                token.generations,
                token.values,
                &mut 64,
            )?;
        } else {
            next.terminal = Some(terminal);
        }
        *state = next;
        Ok(())
    }

    pub fn complete_request(
        &self,
        input: &D::Value,
        state: &mut LiveState<D>,
        request_id: &str,
        response: Value,
    ) -> Result<(), String> {
        let value = self.decode_request_response(state, request_id, response)?;
        let id = request_id
            .parse::<u64>()
            .map_err(|_| "invalid request ID")?;
        self.complete_decoded_activation(input, state, id, value)
    }

    pub(crate) fn decode_request_response(
        &self,
        state: &LiveState<D>,
        request_id: &str,
        response: Value,
    ) -> Result<D::Value, String> {
        self.check_identity(state)?;
        let id = request_id
            .parse::<u64>()
            .map_err(|_| "invalid request ID")?;
        if id.to_string() != request_id {
            return Err("request not outstanding".into());
        }
        state
            .requests
            .get(&id)
            .ok_or("request not outstanding")?
            .schema
            .validate_response(&response)?;
        let name = state
            .ready
            .iter()
            .find(|token| token.id == id)
            .ok_or("request activation not ready")?
            .node
            .as_str();
        let GraphNodeKind::InputRequest {
            decode_response, ..
        } = &self
            .nodes
            .iter()
            .find(|node| node.name == name)
            .ok_or("unknown request node")?
            .kind
        else {
            return Err("request activation is not an input request".into());
        };
        decode_response(response)
    }

    pub fn complete_activation(
        &self,
        input: &D::Value,
        state: &mut LiveState<D>,
        id: u64,
        value: D::Value,
    ) -> Result<(), String> {
        self.check_identity(state)?;
        let token = state
            .ready
            .iter()
            .find(|token| token.id == id)
            .ok_or_else(|| format!("task activation not ready: {id}"))?;
        if self.nodes.iter().any(|node| {
            node.name == token.node && matches!(node.kind, GraphNodeKind::InputRequest { .. })
        }) {
            return Err("input request requires a decoded response".into());
        }
        self.complete_decoded_activation(input, state, id, value)
    }

    fn complete_decoded_activation(
        &self,
        input: &D::Value,
        state: &mut LiveState<D>,
        id: u64,
        value: D::Value,
    ) -> Result<(), String> {
        // Each transition copies the checkpoint. Consider atomic store updates if copies become costly.
        self.check_identity(state)?;
        let mut next = state.clone();
        if next.outcome.is_some() || next.terminal.is_some() {
            return Err("graph already terminal".into());
        }
        let index = next
            .ready
            .iter()
            .position(|token| token.id == id)
            .ok_or_else(|| format!("task activation not ready: {id}"))?;
        let mut token = next.ready.remove(index);
        next.requests.remove(&id);

        next.history.insert(id, (token.node.clone(), value.clone()));
        if let Some(batch_id) = token.batch_id {
            let mut batch = next
                .multi
                .remove(&batch_id)
                .ok_or("missing multi-instance batch")?;
            let index = token.item_index.ok_or("missing multi-instance index")?;
            if batch.results.get(index).is_none_or(Option::is_some) {
                return Err("multi-instance item already committed".into());
            }
            batch.results[index] = Some(value);
            if batch.results.iter().all(Option::is_some) {
                let output = D::batch(
                    &batch.node,
                    batch
                        .results
                        .into_iter()
                        .map(|result| result.unwrap())
                        .collect(),
                )?;
                D::put(&mut next.completed, &batch.node, output.clone())?;
                let mut values = batch.values;
                D::put(&mut values, &batch.node, output)?;
                self.advance(
                    input,
                    &mut next,
                    &batch.node,
                    batch.path,
                    batch.generations,
                    values,
                )?;
            } else {
                if !batch.parallel {
                    let next_index = index + 1;
                    let mut pending = Self::activation(
                        &mut next,
                        &batch.node,
                        batch.path.clone(),
                        batch.generations.clone(),
                        batch.values.clone(),
                    );
                    pending.batch_id = Some(batch_id);
                    pending.item_index = Some(next_index);
                    pending.item = Some(
                        batch
                            .items
                            .get(next_index)
                            .ok_or("missing next multi-instance item")?
                            .clone(),
                    );
                    next.ready.push(pending);
                }
                next.multi.insert(batch_id, batch);
            }
            *state = next;
            return Ok(());
        }
        D::put(&mut token.values, &token.node, value.clone())?;
        D::put(&mut next.completed, &token.node, value)?;
        if let Some(policy) =
            self.nodes
                .iter()
                .find(|node| node.name == token.node)
                .and_then(|node| match &node.kind {
                    GraphNodeKind::TaskLoop(_, policy)
                    | GraphNodeKind::AsyncTaskLoop(_, policy) => Some(policy),
                    _ => None,
                })
        {
            token.iterations = token
                .iterations
                .checked_add(1)
                .ok_or("task iteration count overflow")?;
            let repeat = (policy.condition)(input, &token.values)?;
            if repeat {
                if Self::loop_bound_reached(policy, &token, crate::store::now_ms()) {
                    next.terminal = Some(GraphTerminal::Error("task-iteration-limit".into()));
                } else {
                    token.id = next.next_activation_id;
                    next.next_activation_id += 1;
                    next.ready.push(token);
                }
            } else {
                self.advance(
                    input,
                    &mut next,
                    &token.node,
                    token.path,
                    token.generations,
                    token.values,
                )?;
            }
        } else {
            self.advance(
                input,
                &mut next,
                &token.node,
                token.path,
                token.generations,
                token.values,
            )?;
        }
        *state = next;
        Ok(())
    }

    fn advance(
        &self,
        input: &D::Value,
        state: &mut LiveState<D>,
        source: &str,
        path: Vec<(String, usize)>,
        generations: Vec<u64>,
        values: D::Fields,
    ) -> Result<(), String> {
        self.advance_with_budget(input, state, source, path, generations, values, &mut 64)
    }

    // Recursive traversal carries its activation state explicitly.
    #[allow(clippy::too_many_arguments)]
    fn advance_with_budget(
        &self,
        input: &D::Value,
        state: &mut LiveState<D>,
        source: &str,
        path: Vec<(String, usize)>,
        generations: Vec<u64>,
        values: D::Fields,
        budget: &mut usize,
    ) -> Result<(), String> {
        if *budget == 0 {
            let token = Self::activation(state, source, path, generations, values);
            state.pending.push(token);
            return Ok(());
        }
        *budget -= 1;
        let kind = &self
            .nodes
            .iter()
            .find(|node| node.name == source)
            .ok_or_else(|| format!("unknown node: {source}"))?
            .kind;
        let outgoing: Vec<_> = self
            .links
            .iter()
            .enumerate()
            .filter(|(_, link)| {
                link.source == source
                    && (!matches!(kind, GraphNodeKind::Subprocess { .. }) || link.label.is_none())
            })
            .collect();
        let selected: Vec<usize> = match kind {
            GraphNodeKind::Split("and") => outgoing.iter().map(|(index, _)| *index).collect(),
            GraphNodeKind::Split("xor" | "or") => {
                let mut matches = Vec::new();
                let mut fallback = None;
                for (index, link) in &outgoing {
                    if link.fallback {
                        fallback = Some(*index);
                    } else if link.condition.as_ref().ok_or("missing condition")?(input, &values)? {
                        matches.push(*index);
                        if matches!(kind, GraphNodeKind::Split("xor")) {
                            break;
                        }
                    }
                }
                if matches.is_empty() {
                    vec![fallback.ok_or("missing fallback")?]
                } else {
                    matches
                }
            }
            GraphNodeKind::Split(other) => return Err(format!("unknown split: {other}")),
            _ => outgoing.iter().map(|(index, _)| *index).collect(),
        };
        let generation = if matches!(kind, GraphNodeKind::Split(_)) {
            let id = state.next_activation_id;
            state.next_activation_id += 1;
            state
                .selected
                .insert(format!("{source}#{id}"), selected.clone());
            Some(id)
        } else {
            None
        };
        for index in selected {
            let link = &self.links[index];
            let mut route = path.clone();
            let mut route_generations = generations.clone();
            if let Some(id) = generation {
                route.push((source.into(), index));
                route_generations.push(id);
            }
            self.enter(
                input,
                state,
                link,
                route,
                route_generations,
                values.clone(),
                budget,
            )?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn enter(
        &self,
        input: &D::Value,
        state: &mut LiveState<D>,
        link: &GraphLink<D>,
        mut path: Vec<(String, usize)>,
        mut generations: Vec<u64>,
        values: D::Fields,
        budget: &mut usize,
    ) -> Result<(), String> {
        let node = self
            .nodes
            .iter()
            .find(|node| node.name == link.target)
            .ok_or_else(|| format!("unknown node: {}", link.target))?;
        match &node.kind {
            GraphNodeKind::Start => Err("link into start".into()),
            GraphNodeKind::Subprocess { .. } => {
                let mut token = Self::activation(state, node.name, path, generations, values);
                token.started_at_ms = crate::store::now_ms();
                state.ready.push(token);
                Ok(())
            }
            GraphNodeKind::InputRequest { prompt, schema, .. } => {
                let token = Self::activation(state, node.name, path, generations, values);
                state.requests.insert(
                    token.id,
                    RequestActivation {
                        prompt: (*prompt).into(),
                        schema: schema.clone(),
                    },
                );
                state.ready.push(token);
                Ok(())
            }
            GraphNodeKind::Task(_)
            | GraphNodeKind::TaskWithCancel(_, _)
            | GraphNodeKind::AsyncTask(_) => {
                let token = Self::activation(state, node.name, path, generations, values);
                state.ready.push(token);
                Ok(())
            }
            GraphNodeKind::MultiInstance {
                items, parallel, ..
            }
            | GraphNodeKind::AsyncMultiInstance {
                items, parallel, ..
            } => {
                let entries = items(input, &values)?;
                if entries.is_empty() {
                    let mut values = values;
                    let empty = D::batch(node.name, Vec::new())?;
                    D::put(&mut values, node.name, empty.clone())?;
                    D::put(&mut state.completed, node.name, empty)?;
                    return self.advance_with_budget(
                        input,
                        state,
                        node.name,
                        path,
                        generations,
                        values,
                        budget,
                    );
                }
                let batch_id = state.next_activation_id;
                state.next_activation_id += 1;
                let total = entries.len();
                state.multi.insert(
                    batch_id,
                    MultiProgress {
                        node: node.name.into(),
                        path: path.clone(),
                        generations: generations.clone(),
                        values: values.clone(),
                        items: entries.clone(),
                        results: vec![None; total],
                        parallel: *parallel,
                    },
                );
                for (index, item) in
                    entries
                        .iter()
                        .enumerate()
                        .take(if *parallel { total } else { 1 })
                {
                    let mut token = Self::activation(
                        state,
                        node.name,
                        path.clone(),
                        generations.clone(),
                        values.clone(),
                    );
                    token.batch_id = Some(batch_id);
                    token.item_index = Some(index);
                    token.item = Some(item.clone());
                    state.ready.push(token);
                }
                Ok(())
            }
            GraphNodeKind::TaskLoop(_, policy) | GraphNodeKind::AsyncTaskLoop(_, policy) => {
                let mut values = values;
                if policy.before {
                    let initial = (policy
                        .initial
                        .as_ref()
                        .ok_or("pre-check task loop requires initial result")?)(
                        input, &values
                    )?;
                    D::put(&mut values, node.name, initial.clone())?;
                    if !(policy.condition)(input, &values)? {
                        D::put(&mut state.completed, node.name, initial)?;
                        return self.advance_with_budget(
                            input,
                            state,
                            node.name,
                            path,
                            generations,
                            values,
                            budget,
                        );
                    }
                }
                let mut token = Self::activation(state, node.name, path, generations, values);
                token.started_at_ms = crate::store::now_ms();
                state.ready.push(token);
                Ok(())
            }
            GraphNodeKind::PauseFor(duration) => {
                let millis = i64::try_from(duration.as_millis()).map_err(|e| e.to_string())?;
                let at_ms = crate::store::now_ms()
                    .checked_add(millis)
                    .ok_or("wait duration overflow")?;
                let token = Self::activation(state, node.name, path, generations, values);
                state.waiting.push(WaitActivation { token, at_ms });
                Ok(())
            }
            GraphNodeKind::PauseUntil(evaluate) => {
                let at_ms = evaluate(input, &values)?;
                let token = Self::activation(state, node.name, path, generations, values);
                state.waiting.push(WaitActivation { token, at_ms });
                Ok(())
            }
            GraphNodeKind::Split(_) => {
                self.advance_with_budget(input, state, node.name, path, generations, values, budget)
            }
            GraphNodeKind::Join { kind, split } => {
                let (route_split, branch) = path.pop().ok_or("join without split")?;
                let generation = generations.pop().unwrap_or(0);
                if route_split != *split {
                    return Err(format!("wrong split at join {}", node.name));
                }
                let selected_key = if generation == 0 {
                    split.to_string()
                } else {
                    format!("{split}#{generation}")
                };
                let progress_key = if generation == 0 {
                    node.name.into()
                } else {
                    format!("{}#{generation}", node.name)
                };
                let selected = state
                    .selected
                    .get(&selected_key)
                    .ok_or("missing split generation")?
                    .clone();
                let value = link.value.as_ref().ok_or("join needs value")?(input, &values)?;
                let progress = state
                    .route_progress
                    .entry(progress_key.clone())
                    .or_default();
                if !selected.contains(&branch)
                    || progress.iter().any(|(seen, _, _)| *seen == branch)
                {
                    return Err("duplicate or unexpected join branch".into());
                }
                progress.push((branch, value, values));
                if progress.len() < selected.len() {
                    return Ok(());
                }
                let mut common = progress[0].2.clone();
                let mut branches = Vec::with_capacity(selected.len());
                for index in selected {
                    let (_, value, fields) = progress
                        .iter()
                        .find(|(branch, _, _)| *branch == index)
                        .ok_or("missing join branch")?;
                    D::intersect(&mut common, fields);
                    branches.push((self.branch(split, index)?.label, value.clone()));
                }
                let result = D::join(node.name, kind, branches)?;
                state.route_progress.remove(&progress_key);
                state.selected.remove(&selected_key);
                D::put(&mut state.completed, node.name, result.clone())?;
                D::put(&mut common, node.name, result)?;
                self.advance_with_budget(input, state, node.name, path, generations, common, budget)
            }
            GraphNodeKind::End => {
                state.outcome = Some(link.value.as_ref().ok_or("end needs value")?(
                    input, &values,
                )?);
                Ok(())
            }
            GraphNodeKind::Error => {
                state.terminal = Some(GraphTerminal::Error(node.name.into()));
                Ok(())
            }
            GraphNodeKind::Cancel => {
                state.terminal = Some(GraphTerminal::Cancel(node.name.into()));
                Ok(())
            }
            GraphNodeKind::Terminate => {
                state.terminal = Some(GraphTerminal::Terminate(node.name.into()));
                Ok(())
            }
        }
    }
}
