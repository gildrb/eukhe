use serde::{Deserialize, Serialize};

use super::string_enum::string_enum;

string_enum! {
    pub enum DataCollection {
        Deny => "deny",
        Allow => "allow",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct OpenRouterSortOptions {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub by: Option<String>,
  #[serde(
    default,
    skip_serializing_if = "Option::is_none",
    with = "super::nullable"
  )]
  pub partition: Option<Option<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum OpenRouterSort {
  Metric(String),
  Options(OpenRouterSortOptions),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PriceValue {
  Number(#[serde(serialize_with = "super::js_number::serialize")] f64),
  String(String),
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct OpenRouterMaxPrice {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub prompt: Option<PriceValue>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub completion: Option<PriceValue>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub image: Option<PriceValue>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub audio: Option<PriceValue>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub request: Option<PriceValue>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct OpenRouterPercentiles {
  #[serde(
    default,
    skip_serializing_if = "Option::is_none",
    serialize_with = "super::js_number::option::serialize"
  )]
  pub p50: Option<f64>,
  #[serde(
    default,
    skip_serializing_if = "Option::is_none",
    serialize_with = "super::js_number::option::serialize"
  )]
  pub p75: Option<f64>,
  #[serde(
    default,
    skip_serializing_if = "Option::is_none",
    serialize_with = "super::js_number::option::serialize"
  )]
  pub p90: Option<f64>,
  #[serde(
    default,
    skip_serializing_if = "Option::is_none",
    serialize_with = "super::js_number::option::serialize"
  )]
  pub p99: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum OpenRouterThreshold {
  Number(#[serde(serialize_with = "super::js_number::serialize")] f64),
  Percentiles(OpenRouterPercentiles),
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct OpenRouterRouting {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub allow_fallbacks: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub require_parameters: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub data_collection: Option<DataCollection>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub zdr: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub enforce_distillable_text: Option<bool>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub order: Option<Vec<String>>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub only: Option<Vec<String>>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub ignore: Option<Vec<String>>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub quantizations: Option<Vec<String>>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub sort: Option<OpenRouterSort>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub max_price: Option<OpenRouterMaxPrice>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub preferred_min_throughput: Option<OpenRouterThreshold>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub preferred_max_latency: Option<OpenRouterThreshold>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct VercelGatewayRouting {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub only: Option<Vec<String>>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub order: Option<Vec<String>>,
}
