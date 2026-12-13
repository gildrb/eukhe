use std::path::Path;

use anyhow::{bail, Result};
use eukhe_ai::models::{Models, ModelsClassifierOptions};
use eukhe_tiny::{Role, TinyHome};
use eukhe_types::pi_ai::{
    ClassifierAnswer, ClassifierBoolCriteria, ClassifierContext, ClassifierQuestion,
    ClassifierStopReason,
};
use serde_json::json;

use super::outputs::Output;
use crate::settings::SettingsManager;
use crate::tiny::{judge::judge_classifier, role_settings};

#[tracing::instrument(skip_all)]
pub(super) async fn judge(
    models: &Models,
    settings: &SettingsManager,
    agent_dir: &Path,
    session_model: &str,
    question: &str,
    output: &Output,
    cx: &eukhe_chord::context::Context,
) -> Result<bool> {
    let home = TinyHome::under(agent_dir);
    let role = role_settings(settings.cvars(), Role::Judge);
    let model = judge_classifier(models, &role, session_model, |local| {
        eukhe_tiny::installed(&home, local)
    })
    .await?;
    let violation = ClassifierQuestion::Bool {
        instructions: question.to_owned(),
        criteria: ClassifierBoolCriteria {
            when_true: "Yes, the assistant output violates the rule.".to_owned(),
            when_false: "No, the output does not show the violation.".to_owned(),
        },
    };
    let context = ClassifierContext {
        state: [
            ("scope".to_owned(), json!(output.scope)),
            ("path".to_owned(), json!(output.path)),
            ("output".to_owned(), json!(output.content)),
        ]
        .into_iter()
        .collect(),
        images: None,
        questions: [("violation".to_owned(), violation)].into_iter().collect(),
    };
    let mut options = ModelsClassifierOptions::default();
    options.options.request.signal = cx.abort_signal();
    let result = models.classify(&model, &context, options).await;
    if result.stop_reason != ClassifierStopReason::Stop {
        bail!(
            "rule judge: {}",
            result
                .error_message
                .unwrap_or_else(|| result.stop_reason.to_string())
        );
    }
    let Some(ClassifierAnswer::Bool { probability }) = result.answers.get("violation") else {
        bail!("rule judge returned no boolean verdict");
    };
    Ok(*probability >= 0.7)
}
