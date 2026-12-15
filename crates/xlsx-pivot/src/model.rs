//! A file's pivot as the parser of `gateway/xlsx-pivot.ts` reads it
//! (`PivotDefinition`): what recompute, growth, slicers and charts consume.
//! Numbers stay JavaScript numbers, so an index that is not one reads nothing.
use serde::Deserialize;
use serde_json::{Value, json};

use crate::filters::Filter;
use crate::grouping::Grouping;
use crate::js::at;
use crate::wire::{Cell, JsNum, num};

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Definition {
    #[serde(default)]
    pub first_data_row: f64,
    #[serde(default)]
    pub first_data_col: f64,
    pub fields: Vec<CacheField>,
    pub field_items: Vec<Vec<FieldItem>>,
    pub row_fields: Vec<f64>,
    pub col_fields: Vec<f64>,
    pub row_lines: Vec<Line>,
    pub col_lines: Vec<Line>,
    pub data_fields: Vec<DataField>,
    pub page_fields: Vec<PageField>,
    #[serde(default, deserialize_with = "filters_of")]
    pub filters: Vec<Filter>,
    #[serde(default)]
    pub unsupported: Vec<String>,
}

fn filters_of<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Vec<Filter>, D::Error> {
    let raw = Vec::<Value>::deserialize(deserializer)?;
    raw.iter()
        .map(|value| {
            Filter::from_json(value).map_err(|error| serde::de::Error::custom(error.message()))
        })
        .collect()
}

fn grouping_of<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Grouping>, D::Error> {
    let raw = Option::<Value>::deserialize(deserializer)?;
    Ok(raw
        .filter(|value| !value.is_null())
        .map(|value| Grouping::from_json(&value)))
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheField {
    pub name: String,
    pub shared_items: Vec<Cell>,
    #[serde(default, deserialize_with = "grouping_of")]
    pub grouping: Option<Grouping>,
    #[serde(default)]
    pub formula: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct FieldItem {
    pub x: Option<f64>,
    #[serde(default)]
    pub hidden: bool,
}

impl FieldItem {
    pub fn to_json(&self) -> Value {
        json!({ "x": self.x.map_or(Value::Null, num), "hidden": self.hidden })
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Line {
    pub t: String,
    pub members: Vec<Option<f64>>,
    pub depth: f64,
    pub data_field: f64,
}

impl Line {
    pub fn to_json(&self) -> Value {
        json!({
            "t": self.t,
            "members": self
                .members
                .iter()
                .map(|member| member.map_or(Value::Null, num))
                .collect::<Vec<_>>(),
            "depth": num(self.depth),
            "dataField": num(self.data_field),
        })
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DataField {
    pub name: String,
    pub field: f64,
    pub subtotal: String,
    #[serde(default)]
    pub show_data_as: Option<String>,
    #[serde(default)]
    pub base_field: Option<JsNum>,
    #[serde(default)]
    pub base_item: Option<JsNum>,
    #[serde(default)]
    pub formula: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct PageField {
    pub field: f64,
    pub item: Option<f64>,
}

impl Definition {
    pub fn field(&self, field: f64) -> Option<&CacheField> {
        at(&self.fields, field)
    }

    /// `definition.fields[field]?.sharedItems[x]`
    pub fn shared(&self, field: f64, x: f64) -> Option<&Cell> {
        self.field(field)
            .and_then(|cache| at(&cache.shared_items, x))
    }

    /// `definition.fieldItems[field] ?? []`
    pub fn items(&self, field: f64) -> &[FieldItem] {
        at(&self.field_items, field).map_or(&[], Vec::as_slice)
    }

    pub fn grouping(&self, field: f64) -> Option<&Grouping> {
        self.field(field).and_then(|cache| cache.grouping.as_ref())
    }

    /// `definition.fields[field]?.name`, as a template literal writes it.
    pub fn field_name(&self, field: f64) -> String {
        self.field(field)
            .map_or_else(|| "undefined".to_owned(), |cache| cache.name.clone())
    }

    /// The bucket key of a source cell on a dimension field: a grouped field
    /// buckets the value into its label first (`sourceKey` of pivot-engine).
    pub fn source_key(&self, field: f64, value: &Cell) -> String {
        match self.grouping(field) {
            Some(grouping) => Cell::Str(grouping.group_label(value)).group_key(),
            None => value.group_key(),
        }
    }
}

/// `row[field]`: `undefined` past the row's end.
pub fn cell_at(row: &[Cell], field: f64) -> &Cell {
    at(row, field).unwrap_or(&Cell::Undefined)
}

/// `Math.max`-style index as a JS number into a usize, for keyed lookups.
pub fn index(value: f64) -> Option<usize> {
    (value.fract() == 0.0 && value >= 0.0 && value <= usize::MAX as f64).then_some(value as usize)
}
