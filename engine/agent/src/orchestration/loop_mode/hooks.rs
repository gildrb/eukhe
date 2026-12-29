use std::sync::Arc;

use eukhe_bend::rules::loop_mode::{step, LoopAct, LoopEvent, TurnOutcome};
use eukhe_chord::context::Context;
use eukhe_durable::harness::define::hook;
use eukhe_durable::harness::types::{
  GenerationHooks, HookApi, HookRegistration, YieldContinuation,
};
use eukhe_durable::harness::GENERATION_TASK;
use eukhe_durable::session::SessionResult;
use eukhe_types::input_origin::InputOrigin;
use eukhe_types::pi_ai::{AssistantMessage, UserContent};
use futures::FutureExt;

use super::docs::LOOP_MODE_DOC;
use super::drive::{core_error, decide, iteration_prompt, Facts, Input, LoopHost, Mode};
use crate::orchestration::autonomous::read_doc;

pub(crate) fn generation_hooks(host: &LoopHost) -> HookRegistration {
  let before = host.clone();
  let yielded = host.clone();
  hook(
    &*GENERATION_TASK,
    GenerationHooks {
      before_request: Some(Arc::new(move |_request, api, cx| {
        let host = before.clone();
        let api = api.clone();
        let cx = cx.clone();
        async move {
          host.adopt(&api, &cx).await?;
          Ok(None)
        }
        .boxed()
      })),
      on_yield: Some(Arc::new(move |message, api, cx| {
        let host = yielded.clone();
        let message = message.clone();
        let api = api.clone();
        let cx = cx.clone();
        async move {
          Ok(
            host
              .on_yield(&message, &api, &cx)
              .await?
              .map(|(text, origin)| YieldContinuation {
                r#continue: UserContent::Text(text),
                origin,
              }),
          )
        }
        .boxed()
      })),
      ..GenerationHooks::default()
    },
  )
}

impl LoopHost {
  async fn adopt(&self, api: &HookApi, cx: &Context) -> SessionResult<()> {
    let conversation_id = api.conversation_id();
    if !read_doc(api, &LOOP_MODE_DOC, conversation_id, cx)
      .await?
      .as_ref()
      .is_some_and(super::LoopDoc::waiting_for_prompt)
    {
      return Ok(());
    }
    let conversation = self.conversation(conversation_id, cx).await?;
    let facts = Facts {
      blocked: false,
      funded: true,
    };
    decide(
      &conversation,
      Input::Prompt {
        task_id: api.task_id(),
      },
      facts,
      Mode::Idle,
      true,
      cx,
    )
    .await?;
    Ok(())
  }

  #[tracing::instrument(skip_all)]
  async fn on_yield(
    &self,
    answer: &AssistantMessage,
    api: &HookApi,
    cx: &Context,
  ) -> SessionResult<Option<(String, InputOrigin)>> {
    let conversation_id = api.conversation_id();
    let task_id = api.task_id();
    let Some(doc) = read_doc(api, &LOOP_MODE_DOC, conversation_id, cx)
      .await?
      .filter(|doc| doc.state.phase.is_on())
    else {
      return Ok(None);
    };
    if let Some(record) = doc.yield_record.filter(|record| record.task_id == task_id) {
      let (_, act) = step(&doc.state, &LoopEvent::Restart).map_err(|error| core_error(&error))?;
      return Ok(match act {
        LoopAct::Resume { iteration, text } if iteration == record.iteration => {
          Some(iteration_prompt(&doc, iteration, &text))
        }
        LoopAct::Resume { .. }
        | LoopAct::Rest
        | LoopAct::Submit { .. }
        | LoopAct::Adopt { .. }
        | LoopAct::Judge { .. }
        | LoopAct::Report(_)
        | LoopAct::Defer => None,
      });
    }
    self.adopt(api, cx).await?;
    let conversation = self.conversation(conversation_id, cx).await?;
    self
      .drive(
        &conversation,
        Input::TurnSettled(TurnOutcome::Ran),
        Mode::Yield(task_id),
        Some(answer),
        cx,
      )
      .await
  }
}
