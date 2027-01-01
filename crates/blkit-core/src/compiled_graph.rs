use std::{
    collections::{BTreeMap, HashMap},
    time::Duration,
};

use crate::compiled_scope::Definitions;
pub use crate::compiled_scope::{Executable, IntoExecutables};
pub(crate) mod ai;
mod boundary;
pub(crate) mod http;
mod recovery;
use boundary::Events;
pub use boundary::{Boundary, Condition, Trigger};
mod work;
use crate::evaluation::{AsyncEvaluate, Cancel, Evaluate};
use crate::temporal::{Calendar, CalendarEntry, DTDuration, Date, DateTime, Time, YMDuration};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::Value;
pub use work::{Completion, Producer, Work};

/// The expected kind and owner of a payload in a saved activation.
#[derive(Debug)]
pub enum Payload<'a> {
    Start(&'a str),
    Output(&'a str),
    Item(&'a str),
    Branch(&'a str, Option<&'a str>),
    End(&'a str),
}

/// Distinct roles on either side of an operation. Wrappers for incoming
/// values are constructed by the executor only after identifying their owner.
pub struct Part<V>(pub V);
pub struct Item<V>(pub V);
pub struct End<V>(pub V);
pub enum Task {}
pub enum Aggregate {}
pub enum Joined {}
pub enum Reply {}
pub enum ChildStart {}
pub enum ChildReturn {}
pub enum Branch {}
pub enum Terminal {}
pub enum Edge {}

/// Operations on a compiled declaration scope. The scheduler tracks control
/// flow, while generated code owns all port types and field access.
pub trait GraphData: Send + Sync + 'static {
    type Value: Clone + Send + Sync + Serialize + serde::de::DeserializeOwned;
    type Output<R>: Into<Self::Value> + Send + Sync;
    type Fields: Default + Clone + Send + Sync + Serialize + serde::de::DeserializeOwned;

    fn boundaries(_process: &str) -> &'static [Boundary<Self>]
    where
        Self: Sized,
    {
        &[]
    }
    fn restore_fields(
        fields: &mut Self::Fields,
        valid: &dyn Fn(&str, bool) -> bool,
    ) -> Result<(), String>;
    fn restore_value(expected: Payload<'_>, value: &mut Self::Value) -> Result<(), String>;
    fn put(fields: &mut Self::Fields, node: &str, value: Self::Value) -> Result<(), String>;
    /// Associate selected reply inputs with the accepted activation, never client data.
    fn mark_reply(_fields: &mut Self::Fields, _node: &str, _id: u64) {}
    fn has_field(fields: &Self::Fields, node: &str, batch: bool) -> bool;
    fn clear(fields: &mut Self::Fields, node: &str);
    fn intersect(fields: &mut Self::Fields, other: &Self::Fields);
    fn join(
        node: &str,
        kind: &str,
        branches: Vec<(Option<&str>, Part<Self::Value>)>,
    ) -> Result<Self::Output<Joined>, String>;
    fn batch(node: &str, items: Vec<Item<Self::Value>>) -> Result<Self::Output<Aggregate>, String>;
    fn child_result(
        node: &str,
        value: End<Self::Value>,
    ) -> Result<Self::Output<ChildReturn>, String>;
    fn result(value: End<&Self::Value>) -> Result<Value, String>;
}

pub type GraphCheckpoint = Checkpoint<Value, HashMap<String, Value>>;
pub type LiveState<D> = Live<<D as GraphData>::Value, <D as GraphData>::Fields>;

/// Validated in-memory state. Only a compiled graph can construct it.
/// A read-only view exposes persisted fields for diagnostics.
#[derive(Debug, Serialize)]
#[serde(transparent)]
pub struct Live<V, F> {
    pub(crate) inner: Checkpoint<V, F>,
}

impl<V, F> std::ops::Deref for Live<V, F> {
    type Target = Checkpoint<V, F>;
    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}
impl<V: Clone, F: Clone> Live<V, F> {
    pub(crate) fn fork(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }
}

type Decode<T> = Box<dyn Fn(Value) -> Result<T, String> + Send + Sync>;

/// Generated registrations are immutable once the compiler has paired
/// each evaluator and edge with its owner. Only shared access is exposed.
pub struct CompiledGraph<D: GraphData>(GraphDefinition<D>);

impl<D: GraphData> CompiledGraph<D> {
    pub fn new(definition: GraphDefinition<D>) -> Self {
        Self(definition)
    }
}

impl<D: GraphData> std::ops::Deref for CompiledGraph<D> {
    type Target = GraphDefinition<D>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<D: GraphData> IntoExecutables for Vec<CompiledGraph<D>> {
    fn executables(self) -> Vec<Executable> {
        self.into_iter()
            .map(|graph| graph.0)
            .collect::<Vec<_>>()
            .executables()
    }
}

/// The identifier of a dispatchable activation. Request, timer and child
/// identifiers cannot be used to construct a runnable task.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Runnable(u64);

impl Runnable {
    pub fn id(self) -> u64 {
        self.0
    }
}

pub struct GraphDefinition<D: GraphData> {
    pub namespace: &'static str,
    pub version: &'static str,
    pub name: &'static str,
    pub retry: Option<crate::RetryPolicy>,
    pub deadline: Option<crate::DeadlinePolicy>,
    pub decode_input: Decode<D::Value>,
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
    pub initial: Option<Evaluate<D, D::Output<Task>>>,
    pub before: bool,
    pub max_iterations: Option<u32>,
    pub max_duration: Option<Duration>,
}

pub enum GraphNodeKind<D: GraphData> {
    Ai(crate::inference::Inference<D>),
    Http(crate::outbound::Http<D>),
    Start,
    Subprocess {
        process: &'static str,
        input: Evaluate<D, D::Output<ChildStart>>,
    },
    Task(Evaluate<D, D::Output<Task>>),
    AsyncTask(AsyncEvaluate<D>),
    MultiInstance {
        task: Evaluate<D, D::Output<Task>>,
        items: Evaluate<D, Vec<D::Value>>,
        parallel: bool,
    },
    AsyncMultiInstance {
        task: AsyncEvaluate<D>,
        items: Evaluate<D, Vec<D::Value>>,
        parallel: bool,
    },
    TaskLoop(Evaluate<D, D::Output<Task>>, LoopPolicy<D>),
    AsyncTaskLoop(AsyncEvaluate<D>, LoopPolicy<D>),
    TaskWithCancel(Evaluate<D, D::Output<Task>>, Cancel),
    PauseFor(Duration),
    PauseUntil(Evaluate<D, i64>),
    InputRequest {
        prompt: &'static str,
        schema: RequestSchema,
        decode_response: Decode<D::Output<Reply>>,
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
    pub value: Option<Evaluate<D, D::Output<Edge>>>,
    pub condition: Option<Evaluate<D, bool>>,
    pub fallback: bool,
    pub label: Option<&'static str>,
}

/// A branch cannot be detached from its originating split visit.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
struct Route {
    split: String,
    index: usize,
    generation: u64,
}

/// Runnable item data always includes both coordinates of its batch slot.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BatchPosition<V> {
    pub batch_id: u64,
    pub item_index: usize,
    pub input: V,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
enum Role<V> {
    Ai(ai::Phase),
    Http(http::Phase),
    Task,
    Loop { iterations: u32, started_at_ms: i64 },
    Batch(BatchPosition<V>),
    Request,
    NewChild { entered_at_ms: i64 },
    RunningChild { entered_at_ms: i64 },
    Timer,
    BoundaryEntry { link: usize },
    Continuation,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(bound(deserialize = "V: Deserialize<'de>, F: Deserialize<'de> + Default"))]
struct Activation<V, F> {
    node: String,
    incoming: String,
    path: Vec<Route>,
    id: u64,
    values: F,
    role: Role<V>,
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
struct Slot<V> {
    batch: u64,
    index: usize,
    activation: u64,
    value: V,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct JoinPart<V, F> {
    route: Route,
    value: V,
    fields: F,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(bound(deserialize = "V: Deserialize<'de>, F: Deserialize<'de> + Default"))]
struct MultiProgress<V, F> {
    node: String,
    path: Vec<Route>,
    values: F,
    items: Vec<V>,
    results: Vec<Option<Slot<V>>>,
    parallel: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum GraphTerminal {
    Error(String),
    Cancel(String),
    Terminate(String),
}

fn read_child<
    'de,
    V: Deserialize<'de>,
    F: Deserialize<'de> + Default,
    D: serde::Deserializer<'de>,
>(
    deserializer: D,
) -> Result<Box<Live<V, F>>, D::Error> {
    Checkpoint::deserialize(deserializer).map(|inner| Box::new(Live { inner }))
}

impl<V: Clone, F: Clone> Clone for ChildActivation<V, F> {
    fn clone(&self) -> Self {
        Self {
            process: self.process.clone(),
            input: self.input.clone(),
            checkpoint: Box::new(self.checkpoint.fork()),
            entered_at_ms: self.entered_at_ms,
            first_claimed_at_ms: self.first_claimed_at_ms,
            attempt: self.attempt,
            first_failure_at_ms: self.first_failure_at_ms,
            next_eligible_at_ms: self.next_eligible_at_ms,
            deadline_at_ms: self.deadline_at_ms,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(bound(deserialize = "V: Deserialize<'de>, F: Deserialize<'de> + Default"))]
pub(crate) struct ChildActivation<V, F> {
    pub process: String,
    pub input: V,
    #[serde(deserialize_with = "read_child")]
    pub checkpoint: Box<Live<V, F>>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    boundaries: Option<Events<V, F>>,
    #[serde(skip)]
    clock: Option<i64>,
    #[serde(skip)]
    execution: std::sync::Arc<()>,
    #[serde(default)]
    identity: Option<(String, String, String)>,
    #[serde(default)]
    pub(crate) owner: Vec<(String, u64)>,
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
    route_progress: HashMap<String, Vec<JoinPart<V, F>>>,
    // Committed history grows with visits. Consider per-generation compaction for long-lived cycles.
    #[serde(default)]
    history: HashMap<u64, (String, V)>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) inference: BTreeMap<String, crate::inference::Observation>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    generated: BTreeMap<u64, Vec<crate::inference::FileRef>>,
    #[cfg(feature = "mock-inference")]
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) ai_scripts: BTreeMap<String, usize>,
    #[serde(default)]
    multi: HashMap<u64, MultiProgress<V, F>>,
    #[serde(default)]
    pub(crate) children: HashMap<u64, ChildActivation<V, F>>,
    #[serde(default)]
    requests: BTreeMap<u64, RequestActivation>,
    finish: Option<Result<V, GraphTerminal>>,
}

impl<V, F: Default> Default for Checkpoint<V, F> {
    fn default() -> Self {
        Self {
            version: 4,
            boundaries: None,
            clock: None,
            execution: Default::default(),
            owner: Vec::new(),
            identity: None,
            next_activation_id: 1,
            ready: Vec::new(),
            pending: Vec::new(),
            waiting: Vec::new(),
            completed: F::default(),
            selected: HashMap::new(),
            route_progress: HashMap::new(),
            history: HashMap::new(),
            inference: Default::default(),
            generated: Default::default(),
            #[cfg(feature = "mock-inference")]
            ai_scripts: Default::default(),
            multi: HashMap::new(),
            children: HashMap::new(),
            requests: BTreeMap::new(),
            finish: None,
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
    fn now(&self) -> i64 {
        self.clock.unwrap_or_else(crate::store::now_ms)
    }
    fn next_wake(&self) -> Option<i64> {
        self.waiting
            .iter()
            .map(|w| w.at_ms)
            .chain(self.boundaries.as_ref().and_then(Events::wake))
            .min()
    }
    fn close(&mut self, id: u64) {
        if let Some(events) = &mut self.boundaries {
            events.close(id);
        }
    }

    #[cfg(all(feature = "worker", feature = "local-persistence"))]
    pub(crate) fn initial_wait(&self) -> Option<i64> {
        if self.ready.is_empty() && self.pending.is_empty() {
            self.next_wake()
        } else {
            None
        }
    }

    pub fn outcome(&self) -> Option<&V> {
        self.finish.as_ref().and_then(|done| done.as_ref().ok())
    }
    pub fn terminal(&self) -> Option<&GraphTerminal> {
        self.finish.as_ref().and_then(|done| done.as_ref().err())
    }
    #[cfg(feature = "worker")]
    pub(crate) fn supersede_work(&mut self) {
        self.execution = Default::default();
        for child in self.children.values_mut() {
            child.checkpoint.inner.supersede_work();
        }
    }

    pub(crate) fn finish(&mut self, status: Result<V, GraphTerminal>) {
        if let Some(events) = &mut self.boundaries {
            if !events.sides.is_empty()
                && let Ok(value) = status
            {
                events.hold(value);
                return;
            }
            events.clear();
        }
        self.finish = Some(status);
        self.ready.clear();
        self.waiting.clear();
        self.pending.clear();
        self.requests.clear();
        self.multi.clear();
        self.children.clear();
        self.selected.clear();
        self.route_progress.clear();
    }

    /// Only committed transitions record the answer in this root's history.
    #[cfg(feature = "mock-http")]
    pub fn consumed_root_reply(&self, peer: &str, id: &str) -> bool {
        id.parse::<u64>()
            .ok()
            .and_then(|id| self.history.get(&id))
            .is_some_and(|(name, _)| name == peer)
    }

    /// Outstanding requests at this root peer, excluding nested instances.
    /// Test drivers use these IDs without adding peer names to public requests.
    #[cfg(feature = "mock-http")]
    pub fn root_request_ids(&self, peer: &str) -> Vec<String> {
        self.ready
            .iter()
            .filter(|token| token.node == peer && self.requests.contains_key(&token.id))
            .map(|token| token.id.to_string())
            .collect()
    }

    pub fn requests(&self) -> Vec<InputRequest> {
        if self.finish.is_some() {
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
        if !matches!(
            (self.version, self.boundaries.is_some()),
            (4, false) | (5, true)
        ) {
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
        if self.events().is_empty() != state.boundaries.is_none() {
            return Err("incompatible boundary checkpoint".into());
        }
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
        if !snapshot.owner.is_empty() {
            return Err("checkpoint has a parent activation".into());
        }
        let encoded = serde_json::to_value(snapshot)
            .map_err(|e| format!("checkpoint for {}: {e}", self.name))?;
        let inner = serde_path_to_error::deserialize(encoded)
            .map_err(|e| format!("checkpoint for {}: {e}", self.name))?;
        let mut live = Live { inner };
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

    pub(crate) fn child_deadline(&self, entered: i64, claimed: i64) -> Result<Option<i64>, String> {
        self.deadline
            .as_ref()
            .map(|policy| {
                let duration =
                    i64::try_from(policy.duration.as_millis()).map_err(|_| "deadline overflow")?;
                let origin = if policy.origin == "queued" {
                    entered
                } else {
                    claimed
                };
                origin
                    .checked_add(duration)
                    .ok_or_else(|| "deadline overflow".to_owned())
            })
            .transpose()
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

    fn validate_time(now: i64) -> Result<(), String> {
        if now <= 0 {
            return Err("graph time must be positive Unix milliseconds".into());
        }
        Ok(())
    }

    /// Start with an explicit entry time in Unix milliseconds.
    ///
    /// # Errors
    /// Rejects non-positive times, invalid inputs and failed entry transitions.
    pub fn checkpoint_at(&self, input: &Value, now: i64) -> Result<LiveState<D>, String> {
        Self::validate_time(now)?;
        self.begin_at(&(self.decode_input)(input.clone())?, now)
    }
    pub(crate) fn begin(&self, input: &D::Value) -> Result<LiveState<D>, String> {
        self.begin_at(input, crate::store::now_ms())
    }
    fn begin_at(&self, input: &D::Value, now: i64) -> Result<LiveState<D>, String> {
        let mut state = Live {
            inner: Checkpoint {
                identity: Some(self.identity()),
                version: if self.events().is_empty() { 4 } else { 5 },
                boundaries: (!self.events().is_empty()).then(Events::new),
                clock: Some(now),
                ..Default::default()
            },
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
            D::Fields::default(),
            &mut 64,
        )?;
        state.inner.clock = None;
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
        while state.inner.outcome().is_none() {
            if deadline.is_some_and(|at| crate::store::now_ms() >= at) {
                state
                    .inner
                    .finish(Err(GraphTerminal::Error("timeout".into())));
            }
            self.check_loop_bounds(state, crate::store::now_ms())?;
            if let Some(terminal) = state.terminal() {
                return Err(format!("terminal event: {terminal:?}"));
            }
            if state.inner.ready.is_empty() && self.has_pending(state) {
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
                .inner
                .ready
                .first()
                .ok_or("graph has no active task or terminal")?;
            let id = token.id;
            self.step(input, state, Runnable(id))?;
            immediate_slices = 0;
        }
        if deadline.is_some_and(|at| crate::store::now_ms() >= at) {
            state
                .inner
                .finish(Err(GraphTerminal::Error("timeout".into())));
            return Err("terminal event: Error(\"timeout\")".into());
        }
        D::result(End(state.inner.outcome().unwrap()))
    }

    fn activation(
        state: &mut LiveState<D>,
        link: (&str, &str),
        role: Role<D::Value>,
        path: Vec<Route>,
        values: D::Fields,
    ) -> Activation<D::Value, D::Fields> {
        let id = state.inner.next_activation_id;
        state.inner.next_activation_id += 1;
        Activation {
            node: link.1.into(),
            incoming: link.0.into(),
            path,
            id,
            values,
            role,
        }
    }

    fn loop_bound_reached(
        policy: &LoopPolicy<D>,
        token: &Activation<D::Value, D::Fields>,
        now_ms: i64,
    ) -> bool {
        let Role::Loop {
            iterations,
            started_at_ms,
        } = token.role
        else {
            return false;
        };
        policy
            .max_iterations
            .is_some_and(|limit| iterations >= limit)
            || policy.max_duration.is_some_and(|limit| {
                i64::try_from(limit.as_millis())
                    .is_ok_and(|ms| now_ms.saturating_sub(started_at_ms) >= ms)
            })
    }

    pub(crate) fn elapsed_loop(&self, state: &LiveState<D>, now_ms: i64) -> bool {
        state.ready.iter().any(|token| {
            matches!(token.role, Role::Loop { .. })
                && self.nodes.iter().any(|node| {
                    node.name == token.node
                        && matches!(&node.kind,
                    GraphNodeKind::TaskLoop(_, policy) | GraphNodeKind::AsyncTaskLoop(_, policy)
                    if Self::loop_bound_reached(policy, token, now_ms))
                })
        })
    }

    pub fn check_loop_bounds(&self, state: &mut LiveState<D>, now_ms: i64) -> Result<(), String> {
        self.check_identity(state)?;
        if state.finish.is_some() {
            return Ok(());
        }
        if self.elapsed_loop(state, now_ms) {
            state
                .inner
                .finish(Err(GraphTerminal::Error("task-iteration-limit".into())));
        }
        Ok(())
    }

    pub fn has_pending(&self, state: &LiveState<D>) -> bool {
        !state.inner.pending.is_empty()
    }

    pub fn resume_pending(&self, input: &D::Value, state: &mut LiveState<D>) -> Result<(), String> {
        self.check_identity(state)?;
        let mut next = state.fork();
        let mut budget = 64;
        let mut deferred = Vec::new();
        for token in std::mem::take(&mut next.inner.pending) {
            if next.finish.is_some() {
                break;
            }
            if budget == 0 {
                deferred.push(token);
                continue;
            }
            if let Role::BoundaryEntry { link } = token.role {
                let edge = self.links.get(link).ok_or("unknown pending boundary")?;
                self.enter(
                    input,
                    &mut next,
                    edge,
                    token.path,
                    token.values,
                    &mut budget,
                )?;
                continue;
            }
            self.advance_with_budget(
                input,
                &mut next,
                &token.node,
                token.path,
                token.values,
                &mut budget,
            )?;
        }
        if next.finish.is_some() {
            deferred.clear();
        }
        deferred.append(&mut next.inner.pending);
        next.inner.pending = deferred;
        *state = next;
        Ok(())
    }

    pub fn runnable<'a>(&self, state: &'a LiveState<D>) -> Vec<(Runnable, &'a str)> {
        state
            .ready
            .iter()
            .filter(|token| matches!(token.role, Role::Task | Role::Loop { .. } | Role::Batch(_)))
            .map(|token| (Runnable(token.id), token.node.as_str()))
            .collect()
    }

    pub fn ready_activations<'a>(&self, state: &'a LiveState<D>) -> Vec<(u64, &'a str)> {
        state
            .inner
            .ready
            .iter()
            .map(|token| (token.id, token.node.as_str()))
            .collect()
    }

    #[cfg(feature = "worker")]
    pub(crate) fn initialize_child(
        &self,
        state: &mut LiveState<D>,
        id: u64,
        mut child: ChildActivation<D::Value, D::Fields>,
    ) -> Result<(), String> {
        let token = state
            .inner
            .ready
            .iter_mut()
            .find(|token| token.id == id)
            .ok_or("missing subprocess activation")?;
        let Role::NewChild { entered_at_ms } = token.role else {
            return Err("subprocess already initialized".into());
        };
        token.role = Role::RunningChild { entered_at_ms };
        child.checkpoint.inner.owner = state.inner.owner.clone();
        child.checkpoint.inner.owner.push((self.name.into(), id));
        state.inner.children.insert(id, child);
        Ok(())
    }

    #[cfg(feature = "worker")]
    pub(crate) fn activation_started_at(
        &self,
        state: &LiveState<D>,
        id: u64,
    ) -> Result<i64, String> {
        self.check_identity(state)?;
        state
            .inner
            .ready
            .iter()
            .find(|token| token.id == id)
            .and_then(|token| match token.role {
                Role::NewChild { entered_at_ms } => Some(entered_at_ms),
                _ => None,
            })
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
            .inner
            .ready
            .iter()
            .find(|token| token.id == id)
            .ok_or("task activation not ready")?;
        Ok(match &token.role {
            Role::Batch(item) => &item.input,
            _ => input,
        })
    }

    pub fn activation_values<'a>(
        &self,
        state: &'a LiveState<D>,
        id: u64,
    ) -> Result<&'a D::Fields, String> {
        let token = state
            .inner
            .ready
            .iter()
            .find(|token| token.id == id)
            .ok_or("task activation not ready")?;
        self.check_identity(state)?;
        Ok(&token.values)
    }

    pub fn waiting_until(&self, state: &LiveState<D>) -> Option<i64> {
        state.next_wake()
    }

    /// Advance eligible timers and pauses at a positive Unix millisecond instant.
    ///
    /// # Errors
    /// Rejects non-positive times, incompatible checkpoints and failed transitions.
    pub fn resume_due(
        &self,
        input: &D::Value,
        state: &mut LiveState<D>,
        at_ms: i64,
    ) -> Result<(), String> {
        Self::validate_time(at_ms)?;
        self.check_identity(state)?;
        if state.finish.is_some() {
            return Ok(());
        }
        let mut next = state.fork();
        next.inner.clock = Some(at_ms);
        self.fire_due(input, &mut next, at_ms)?;
        let mut future = Vec::new();
        let waiting = std::mem::take(&mut next.inner.waiting);
        for wait in waiting {
            if next.finish.is_some() {
                future.clear();
                break;
            }
            if wait.at_ms <= at_ms {
                next.inner.close(wait.token.id);
                self.advance(
                    input,
                    &mut next,
                    &wait.token.node,
                    wait.token.path,
                    wait.token.values,
                )?;
            } else {
                future.push(wait);
            }
        }
        if next.finish.is_none() {
            next.inner.waiting.extend(future);
        }
        next.inner.clock = None;
        *state = next;
        Ok(())
    }

    pub fn ready<'a>(&self, state: &'a LiveState<D>) -> Vec<&'a str> {
        state
            .inner
            .ready
            .iter()
            .map(|token| token.node.as_str())
            .collect()
    }

    #[cfg(feature = "worker")]
    fn complete_subprocess_terminal(
        &self,
        input: &D::Value,
        state: &mut LiveState<D>,
        id: u64,
        terminal: GraphTerminal,
    ) -> Result<(), String> {
        self.check_identity(state)?;
        let mut next = state.fork();
        let index = next
            .inner
            .ready
            .iter()
            .position(|token| token.id == id)
            .ok_or("subprocess activation not ready")?;
        let mut token = next.inner.ready.remove(index);
        next.inner.children.remove(&id);
        D::clear(&mut token.values, &token.node);
        next.inner.close(id);
        let outcome = match &terminal {
            GraphTerminal::Error(_) => "error",
            GraphTerminal::Cancel(_) => "cancel",
            GraphTerminal::Terminate(_) => "terminate",
        };
        let selected = match &terminal {
            GraphTerminal::Error(reason)
                if !matches!(reason.as_str(), "timeout" | "task-iteration-limit") =>
            {
                self.error_link(&token.node, outcome, reason, None)?
            }
            _ => self
                .links
                .iter()
                .find(|link| link.source == token.node && link.label == Some(outcome)),
        };
        if let Some(link) = selected {
            self.enter(input, &mut next, link, token.path, token.values, &mut 64)?;
        } else {
            next.inner.finish(Err(terminal));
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
        self.complete_decoded_activation::<Reply>(input, state, id, value)
    }

    pub(crate) fn decode_request_response(
        &self,
        state: &LiveState<D>,
        request_id: &str,
        response: Value,
    ) -> Result<D::Output<Reply>, String> {
        self.check_identity(state)?;
        let id = request_id
            .parse::<u64>()
            .map_err(|_| "invalid request ID")?;
        if id.to_string() != request_id {
            return Err("request not outstanding".into());
        }
        state
            .inner
            .requests
            .get(&id)
            .ok_or("request not outstanding")?
            .schema
            .validate_response(&response)?;
        let name = state
            .inner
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

    #[cfg(feature = "worker")]
    pub(crate) fn finish_child(
        &self,
        input: &D::Value,
        state: &mut LiveState<D>,
        id: u64,
    ) -> Result<(), String> {
        let token = state
            .inner
            .ready
            .iter()
            .find(|token| token.id == id)
            .ok_or("subprocess not ready")?;
        let child = state.inner.children.get(&id).ok_or("missing child")?;
        if let Some(terminal) = child.checkpoint.terminal() {
            let terminal = terminal.clone();
            return self.complete_subprocess_terminal(input, state, id, terminal);
        }
        let result = child
            .checkpoint
            .outcome()
            .cloned()
            .ok_or("missing child result")?;
        let value = D::child_result(&token.node, End(result))?;
        self.complete_decoded_activation::<ChildReturn>(input, state, id, value)
    }

    fn complete_decoded_activation<R>(
        &self,
        input: &D::Value,
        state: &mut LiveState<D>,
        id: u64,
        value: D::Output<R>,
    ) -> Result<(), String> {
        self.complete_value(input, state, id, value.into())
    }

    fn complete_value(
        &self,
        input: &D::Value,
        state: &mut LiveState<D>,
        id: u64,
        mut value: D::Value,
    ) -> Result<(), String> {
        // Each transition copies the checkpoint. Consider atomic store updates if copies become costly.
        self.check_identity(state)?;
        let mut next = state.fork();
        if next.finish.is_some() {
            return Err("graph already terminal".into());
        }
        let index = next
            .inner
            .ready
            .iter()
            .position(|token| token.id == id)
            .ok_or_else(|| format!("task activation not ready: {id}"))?;
        let mut token = next.inner.ready.remove(index);
        next.inner.requests.remove(&id);
        next.inner.children.remove(&id);

        // Check the erased owner before recording even a partial result.
        if matches!(token.role, Role::Batch(_)) {
            D::restore_value(Payload::Output(&token.node), &mut value)?;
        }
        next.inner
            .history
            .insert(id, (token.node.clone(), value.clone()));
        if let Role::Batch(ref item) = token.role {
            let batch_id = item.batch_id;
            let mut batch = next
                .inner
                .multi
                .remove(&batch_id)
                .ok_or("missing multi-instance batch")?;
            let index = item.item_index;
            if batch.results.get(index).is_none_or(Option::is_some) {
                return Err("multi-instance item already committed".into());
            }
            batch.results[index] = Some(Slot {
                batch: batch_id,
                index,
                activation: id,
                value,
            });
            if batch.results.iter().all(Option::is_some) {
                let output: D::Value = D::batch(
                    &batch.node,
                    batch
                        .results
                        .into_iter()
                        .map(|result| Item(result.unwrap().value))
                        .collect(),
                )?
                .into();
                D::put(&mut next.inner.completed, &batch.node, output.clone())?;
                let mut values = batch.values;
                next.inner.close(batch_id);
                self.publish(input, &mut next, &batch.node, &batch.path, &output)?;
                D::put(&mut values, &batch.node, output)?;
                self.advance(input, &mut next, &batch.node, batch.path, values)?;
            } else {
                if !batch.parallel {
                    let next_index = index + 1;
                    let input = batch
                        .items
                        .get(next_index)
                        .ok_or("missing next multi-instance item")?
                        .clone();
                    let pending = Self::activation(
                        &mut next,
                        (&token.incoming, &batch.node),
                        Role::Batch(BatchPosition {
                            batch_id,
                            item_index: next_index,
                            input,
                        }),
                        batch.path.clone(),
                        batch.values.clone(),
                    );
                    next.inner.ready.push(pending);
                }
                next.inner.multi.insert(batch_id, batch);
            }
            *state = next;
            return Ok(());
        }
        D::put(&mut token.values, &token.node, value.clone())?;
        // The reply owns its own request. Other hosts must see their due
        // timers before this reply can publish a new condition value.
        if matches!(token.role, Role::Request) && next.boundaries.is_some() {
            next.inner.close(id);
            let now = next.now();
            self.fire_due(input, &mut next, now)?;
        }
        self.publish(input, &mut next, &token.node, &token.path, &value)?;
        D::put(&mut next.inner.completed, &token.node, value)?;
        if next.finish.is_some() {
            *state = next;
            return Ok(());
        }
        if matches!(token.role, Role::Request) {
            D::mark_reply(&mut token.values, &token.node, id);
            D::mark_reply(&mut next.inner.completed, &token.node, id);
        }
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
            let Role::Loop { iterations, .. } = &mut token.role else {
                return Err("missing loop state".into());
            };
            *iterations = iterations
                .checked_add(1)
                .ok_or("task iteration count overflow")?;
            let repeat = (policy.condition)(input, &token.values)?;
            if repeat {
                if Self::loop_bound_reached(policy, &token, next.now()) {
                    next.inner
                        .finish(Err(GraphTerminal::Error("task-iteration-limit".into())));
                } else {
                    let new_id = next.next_activation_id;
                    if let Some(events) = &mut next.inner.boundaries {
                        events.repeat(token.id, new_id);
                    }
                    token.id = new_id;
                    next.inner.next_activation_id += 1;
                    next.inner.ready.push(token);
                }
            } else {
                next.inner.close(id);
                self.advance(input, &mut next, &token.node, token.path, token.values)?;
            }
        } else {
            next.inner.close(id);
            self.advance(input, &mut next, &token.node, token.path, token.values)?;
        }
        *state = next;
        Ok(())
    }

    fn advance(
        &self,
        input: &D::Value,
        state: &mut LiveState<D>,
        source: &str,
        path: Vec<Route>,
        values: D::Fields,
    ) -> Result<(), String> {
        self.advance_with_budget(input, state, source, path, values, &mut 64)
    }

    fn advance_with_budget(
        &self,
        input: &D::Value,
        state: &mut LiveState<D>,
        source: &str,
        path: Vec<Route>,
        values: D::Fields,
        budget: &mut usize,
    ) -> Result<(), String> {
        if state.finish.is_some() {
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
            .filter(|(index, link)| {
                self.boundary(*index).is_none()
                    && link.source == source
                    && (!matches!(
                        kind,
                        GraphNodeKind::Subprocess { .. }
                            | GraphNodeKind::Http(_)
                            | GraphNodeKind::Ai(_)
                    ) || link.label.is_none())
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
            let id = state.inner.next_activation_id;
            state.inner.next_activation_id += 1;
            state
                .inner
                .selected
                .insert(format!("{source}#{id}"), selected.clone());
            Some(id)
        } else {
            None
        };
        for index in selected {
            if state.finish.is_some() {
                break;
            }
            let link = &self.links[index];
            let mut route = path.clone();
            if let Some(id) = generation {
                route.push(Route {
                    split: source.into(),
                    index,
                    generation: id,
                });
            }
            self.enter(input, state, link, route, values.clone(), budget)?;
        }
        Ok(())
    }

    fn enter(
        &self,
        input: &D::Value,
        state: &mut LiveState<D>,
        link: &GraphLink<D>,
        mut path: Vec<Route>,
        values: D::Fields,
        budget: &mut usize,
    ) -> Result<(), String> {
        if state.finish.is_some() || self.arm(input, state, link.target, &path, &values, budget)? {
            return Ok(());
        }
        let origin = (link.source, link.target);
        // Automatic nodes can yield to the scheduler after a long chain.
        // Keep their incoming link so recovery can check the continuation.
        let advance = |state: &mut LiveState<D>, path, values, budget: &mut usize| {
            if *budget == 0 {
                let token = Self::activation(state, origin, Role::Continuation, path, values);
                state.inner.pending.push(token);
                return Ok(());
            }
            self.advance_with_budget(input, state, link.target, path, values, budget)
        };
        let node = self
            .nodes
            .iter()
            .find(|node| node.name == link.target)
            .ok_or_else(|| format!("unknown node: {}", link.target))?;
        match &node.kind {
            GraphNodeKind::Start => Err("link into start".into()),
            GraphNodeKind::Subprocess { .. } => {
                let token = Self::activation(
                    state,
                    origin,
                    Role::NewChild {
                        entered_at_ms: state.now(),
                    },
                    path,
                    values,
                );
                state.inner.ready.push(token);
                Ok(())
            }
            GraphNodeKind::InputRequest { prompt, schema, .. } => {
                let token = Self::activation(state, origin, Role::Request, path, values);
                state.inner.requests.insert(
                    token.id,
                    RequestActivation {
                        prompt: (*prompt).into(),
                        schema: schema.clone(),
                    },
                );
                state.inner.ready.push(token);
                Ok(())
            }
            GraphNodeKind::Ai(call) => {
                if call.node() != node.name
                    || call.contract().namespace != self.namespace
                    || call.contract().version != self.version
                {
                    return Err("AI producer or scope mismatch".into());
                }
                let token =
                    Self::activation(state, origin, Role::Ai(ai::Phase::Ready), path, values);
                state.inner.ready.push(token);
                Ok(())
            }
            GraphNodeKind::Http(_) => {
                let token =
                    Self::activation(state, origin, Role::Http(http::Phase::Ready), path, values);
                state.inner.ready.push(token);
                Ok(())
            }
            GraphNodeKind::Task(_)
            | GraphNodeKind::TaskWithCancel(_, _)
            | GraphNodeKind::AsyncTask(_) => {
                let token = Self::activation(state, origin, Role::Task, path, values);
                state.inner.ready.push(token);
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
                    let empty: D::Value = D::batch(node.name, Vec::new())?.into();
                    D::put(&mut values, node.name, empty.clone())?;
                    let current = state.next_activation_id;
                    state.inner.close(current);
                    self.publish(input, state, node.name, &path, &empty)?;
                    D::put(&mut state.inner.completed, node.name, empty)?;
                    return advance(state, path, values, budget);
                }
                let batch_id = state.inner.next_activation_id;
                state.inner.next_activation_id += 1;
                let total = entries.len();
                state.inner.multi.insert(
                    batch_id,
                    MultiProgress {
                        node: node.name.into(),
                        path: path.clone(),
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
                    let token = Self::activation(
                        state,
                        origin,
                        Role::Batch(BatchPosition {
                            batch_id,
                            item_index: index,
                            input: item.clone(),
                        }),
                        path.clone(),
                        values.clone(),
                    );
                    state.inner.ready.push(token);
                }
                Ok(())
            }
            GraphNodeKind::TaskLoop(_, policy) | GraphNodeKind::AsyncTaskLoop(_, policy) => {
                let mut values = values;
                if policy.before {
                    let initial: D::Value = (policy
                        .initial
                        .as_ref()
                        .ok_or("pre-check task loop requires initial result")?)(
                        input, &values
                    )?
                    .into();
                    D::put(&mut values, node.name, initial.clone())?;
                    if !(policy.condition)(input, &values)? {
                        let current = state.next_activation_id;
                        state.inner.close(current);
                        self.publish(input, state, node.name, &path, &initial)?;
                        D::put(&mut state.inner.completed, node.name, initial)?;
                        return advance(state, path, values, budget);
                    }
                }
                let token = Self::activation(
                    state,
                    origin,
                    Role::Loop {
                        iterations: 0,
                        started_at_ms: state.now(),
                    },
                    path,
                    values,
                );
                state.inner.ready.push(token);
                Ok(())
            }
            GraphNodeKind::PauseFor(duration) => {
                let millis = i64::try_from(duration.as_millis()).map_err(|e| e.to_string())?;
                let at_ms = state
                    .now()
                    .checked_add(millis)
                    .ok_or("wait duration overflow")?;
                let token = Self::activation(state, origin, Role::Timer, path, values);
                state.inner.waiting.push(WaitActivation { token, at_ms });
                Ok(())
            }
            GraphNodeKind::PauseUntil(evaluate) => {
                let at_ms = evaluate(input, &values)?;
                let token = Self::activation(state, origin, Role::Timer, path, values);
                state.inner.waiting.push(WaitActivation { token, at_ms });
                Ok(())
            }
            GraphNodeKind::Split(_) => advance(state, path, values, budget),
            GraphNodeKind::Join { kind, split } => {
                let Route {
                    split: route_split,
                    index: branch,
                    generation,
                } = path.pop().ok_or("join without split")?;
                if route_split != *split {
                    return Err(format!("wrong split at join {}", node.name));
                }
                let selected_key = format!("{split}#{generation}");
                let progress_key = format!("{}#{generation}", node.name);
                let selected = state
                    .inner
                    .selected
                    .get(&selected_key)
                    .ok_or("missing split generation")?
                    .clone();
                let value = link.value.as_ref().ok_or("join needs value")?(input, &values)?.into();
                let progress = state
                    .inner
                    .route_progress
                    .entry(progress_key.clone())
                    .or_default();
                if !selected.contains(&branch)
                    || progress.iter().any(|part| part.route.index == branch)
                {
                    return Err("duplicate or unexpected join branch".into());
                }
                progress.push(JoinPart {
                    route: Route {
                        split: route_split,
                        index: branch,
                        generation,
                    },
                    value,
                    fields: values,
                });
                if progress.len() < selected.len() {
                    return Ok(());
                }
                let mut common = progress[0].fields.clone();
                let mut branches = Vec::with_capacity(selected.len());
                for index in selected {
                    let part = progress
                        .iter()
                        .find(|part| part.route.index == index)
                        .ok_or("missing join branch")?;
                    D::intersect(&mut common, &part.fields);
                    branches.push((self.branch(split, index)?.label, Part(part.value.clone())));
                }
                let result: D::Value = D::join(node.name, kind, branches)?.into();
                state.inner.route_progress.remove(&progress_key);
                state.inner.selected.remove(&selected_key);
                if let Some(events) = &mut state.inner.boundaries {
                    events.joined(generation);
                }
                self.publish(input, state, node.name, &path, &result)?;
                D::put(&mut state.inner.completed, node.name, result.clone())?;
                D::put(&mut common, node.name, result)?;
                advance(state, path, common, budget)
            }
            GraphNodeKind::End if link.value.is_none() && state.boundaries.is_some() => {
                self.end_side(state, &path)
            }
            GraphNodeKind::End => {
                state
                    .inner
                    .finish(Ok(link.value.as_ref().ok_or("end needs value")?(
                        input, &values,
                    )?
                    .into()));
                Ok(())
            }
            GraphNodeKind::Error => {
                state
                    .inner
                    .finish(Err(GraphTerminal::Error(node.name.into())));
                Ok(())
            }
            GraphNodeKind::Cancel => {
                state
                    .inner
                    .finish(Err(GraphTerminal::Cancel(node.name.into())));
                Ok(())
            }
            GraphNodeKind::Terminate => {
                state
                    .inner
                    .finish(Err(GraphTerminal::Terminate(node.name.into())));
                Ok(())
            }
        }
    }
}
