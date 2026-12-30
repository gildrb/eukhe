use eukhe_chord::context::AbortSignal;
use eukhe_types::pi_ai::{
  IndexMap, JsonObject, JsonValue, Model, ModelThinkingLevel, ProviderHeaders, ThinkingBudgets,
  ToolChoice, TranscriptContext,
};
use serde::Deserialize;

use super::super::simple_options::{
  budgets_call, build_base_options, write_budgets, write_customs,
};
use super::{
  get_disabled_google_thinking_config, resolve_google_thinking_level, to_google_thinking_level,
  uses_google_thinking_level, GoogleApiThinkingLevel, ResolvedGoogleThinkingLevel,
};
use crate::models::clamp_thinking_level;
use crate::quirks::Quirks;
use crate::types::{ProviderStreamOptions, SimpleStreamOptions, StreamOptions};
use crate::utils::diagnostics::{ErrorObject, Thrown};
use crate::utils::headers::provider_headers_to_record;
use crate::utils::pi_user_agent::get_pi_user_agent;

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GoogleThinkingOptions {
  pub enabled: bool,
  #[serde(default)]
  pub budget_tokens: Option<i64>,
  #[serde(default)]
  pub level: Option<GoogleApiThinkingLevel>,
}

impl GoogleThinkingOptions {
  pub(super) fn config(&self, model: &Model) -> Result<JsonValue, Thrown> {
    if !self.enabled {
      return get_disabled_google_thinking_config(model);
    }
    let mut config = JsonObject::new();
    config.insert("includeThoughts".into(), true.into());
    if let Some(level) = self.level {
      config.insert("thinkingLevel".into(), level.as_str().into());
    } else if let Some(budget) = self.budget_tokens {
      config.insert("thinkingBudget".into(), budget.into());
    }
    Ok(JsonValue::Object(config))
  }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct GoogleRequestOptions {
  pub stream: StreamOptions,
  pub tool_choice: Option<String>,
  pub allowed_function_names: Option<Vec<String>>,
  pub thinking: Option<GoogleThinkingOptions>,
  pub project: Option<String>,
  pub location: Option<String>,
}

fn extra_option<T: serde::de::DeserializeOwned>(
  extra: &mut JsonObject,
  key: &str,
) -> Result<Option<T>, Thrown> {
  serde_json::from_value(extra.shift_remove(key).unwrap_or(JsonValue::Null))
    .map_err(|error| ErrorObject::new(format!("Invalid Google option \"{key}\": {error}")).thrown())
}

impl GoogleRequestOptions {
  /// # Errors
  pub(crate) fn from_provider_options(options: ProviderStreamOptions) -> Result<Self, Thrown> {
    let ProviderStreamOptions { stream, mut extra } = options;
    Ok(Self {
      tool_choice: extra_option(&mut extra, "toolChoice")?,
      allowed_function_names: extra_option(&mut extra, "allowedFunctionNames")?,
      thinking: extra_option(&mut extra, "thinking")?,
      project: extra_option(&mut extra, "project")?,
      location: extra_option(&mut extra, "location")?,
      stream,
    })
  }

  pub(crate) fn signal(&self) -> Option<&AbortSignal> {
    self.stream.request.signal.as_ref()
  }
}

/// # Errors
pub(crate) fn simple_request_options(
  model: &Model,
  context: &TranscriptContext,
  options: SimpleStreamOptions,
  api_key: Option<&str>,
) -> Result<GoogleRequestOptions, Thrown> {
  let stream = build_base_options(model, context, Some(&options), api_key);
  let SimpleStreamOptions {
    tool_choice,
    reasoning,
    thinking_budgets,
    ..
  } = options;
  let (tool_choice, allowed_function_names) = match tool_choice {
    None => (None, None),
    Some(ToolChoice::Auto) => (Some("auto"), None),
    Some(ToolChoice::None) => (Some("none"), None),
    Some(ToolChoice::Required) => (Some("any"), None),
    Some(ToolChoice::Tool(name)) => (Some("any"), Some(vec![name])),
  };
  let clamped = reasoning.and_then(|reasoning| {
    clamp_thinking_level(model, ModelThinkingLevel::from(reasoning)).reasoning()
  });
  let mut thinking = GoogleThinkingOptions::default();
  if let Some(level) = clamped {
    let resolved = resolve_google_thinking_level(model, level)?;
    thinking.enabled = true;
    if uses_google_thinking_level(model) {
      thinking.level = Some(to_google_thinking_level(resolved));
    } else {
      thinking.budget_tokens = Some(google_thinking_budget(
        model,
        resolved,
        thinking_budgets.as_ref(),
      )?);
    }
  }
  Ok(GoogleRequestOptions {
    stream,
    tool_choice: tool_choice.map(str::to_owned),
    allowed_function_names,
    thinking: Some(thinking),
    ..GoogleRequestOptions::default()
  })
}

pub(crate) fn pi_headers(
  model: &Model,
  options_headers: Option<&ProviderHeaders>,
) -> Option<IndexMap<String, String>> {
  let mut spread = ProviderHeaders::new();
  spread.insert(
    "User-Agent".to_owned(),
    Some(get_pi_user_agent().to_owned()),
  );
  spread.extend(
    model
      .headers
      .iter()
      .flatten()
      .map(|(name, value)| (name.clone(), Some(value.clone()))),
  );
  spread.extend(
    options_headers
      .into_iter()
      .flatten()
      .map(|(name, value)| (name.clone(), value.clone())),
  );
  provider_headers_to_record(&[Some(&spread)])
}

/// # Errors
pub fn google_thinking_budget(
  model: &Model,
  level: ResolvedGoogleThinkingLevel,
  custom_budgets: Option<&ThinkingBudgets>,
) -> Result<i64, Thrown> {
  let rule = Quirks::of(model).thinking_budgets();
  let budget = budgets_call(
    3,
    |writer| {
      writer.optional(rule, |writer, budgets| {
        write_budgets(writer, budgets);
        writer
      });
      write_customs(writer, custom_budgets);
      writer.tag(level as u32);
    },
    |reader| {
      let tag = reader.tag_of(3, "a Google budget")?;
      Ok(if tag == 0 {
        GoogleBudget::Dynamic
      } else if tag == 1 {
        GoogleBudget::Tokens(reader.nat()?)
      } else {
        GoogleBudget::Unordered
      })
    },
  )
  .map_err(|error| ErrorObject::new(error.to_string()).thrown())?;
  match budget {
    GoogleBudget::Dynamic => Ok(-1),
    GoogleBudget::Tokens(tokens) => {
      i64::try_from(tokens).map_err(|error| ErrorObject::new(error.to_string()).thrown())
    }
    GoogleBudget::Unordered => Err(
      ErrorObject::new(format!(
        "The thinking_budgets rule of {}/{} is not ordered (minimal <= low <= medium <= high)",
        model.provider, model.id
      ))
      .thrown(),
    ),
  }
}

enum GoogleBudget {
  Dynamic,
  Tokens(u64),
  Unordered,
}
