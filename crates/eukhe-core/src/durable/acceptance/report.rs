use std::sync::Arc;

use eukhe_bend::rules::verify::Answer;
use eukhe_chord::context::Context;
use eukhe_durable::types::ConversationId;
use futures::future::BoxFuture;
use futures::FutureExt;

use super::evidence::MAX_JUDGE_EVIDENCE_CHARS;
use super::evidence::{read_answer, Judge, JudgeQuestion, JudgeReply, JudgeRequest, ModelJudge};
use crate::durable::{EukheSession, HarnessCell};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnswerReading {
  Done,
  Left(Vec<String>),
  Unjudged(String),
}

#[must_use]
pub fn session_judge(session: &EukheSession) -> Arc<dyn Judge> {
  let deps = session.deps();
  Arc::new(ModelJudge {
    harness: deps.harness.clone(),
    models: deps.models.clone(),
  })
}

pub(crate) fn answer_judge(
  harness: HarnessCell,
  models: eukhe_ai::models::Models,
) -> Arc<dyn Judge> {
  Arc::new(AnswerJudge(ModelJudge { harness, models }))
}

struct AnswerJudge(ModelJudge);

impl Judge for AnswerJudge {
  fn judge(&self, request: JudgeRequest, cx: &Context) -> BoxFuture<'_, JudgeReply> {
    let cx = cx.clone();
    async move {
      let faux = match self.0.session_model(request.conversation_id, &cx).await {
        Ok(selector) => selector
          .as_deref()
          .and_then(|selector| selector.split_once('/'))
          .and_then(|(provider, id)| self.0.models.get_model(provider, id))
          .is_some_and(|model| model.api.as_str().split(':').next() == Some(FAUX_API)),
        Err(error) => return JudgeReply::Unavailable(error.to_string()),
      };
      if faux {
        return JudgeReply::Unavailable(
          "a faux model answers its script in order: it takes no judge request".to_owned(),
        );
      }
      self.0.judge(request, &cx).await
    }
    .boxed()
  }
}

const FAUX_API: &str = "faux";

pub async fn read_final_answer(
  judge: &dyn Judge,
  conversation_id: ConversationId,
  answer: &str,
  cx: &Context,
) -> AnswerReading {
  read_answer_for(judge, JudgeQuestion::Report, conversation_id, answer, cx).await
}

pub(crate) async fn read_work_left(
  judge: &dyn Judge,
  conversation_id: ConversationId,
  answer: &str,
  cx: &Context,
) -> AnswerReading {
  read_answer_for(judge, JudgeQuestion::WorkLeft, conversation_id, answer, cx).await
}

async fn read_answer_for(
  judge: &dyn Judge,
  question: JudgeQuestion,
  conversation_id: ConversationId,
  answer: &str,
  cx: &Context,
) -> AnswerReading {
  let reply = judge
    .judge(
      JudgeRequest {
        conversation_id,
        question,
        evidence: answer.chars().take(MAX_JUDGE_EVIDENCE_CHARS).collect(),
        model: None,
      },
      cx,
    )
    .await;
  reading(&reply)
}

fn reading(reply: &JudgeReply) -> AnswerReading {
  match (reply, read_answer(reply)) {
    (JudgeReply::Text(_), Answer::Yes) => AnswerReading::Done,
    (JudgeReply::Text(text), Answer::No) => AnswerReading::Left(left_items(text)),
    (JudgeReply::Text(text), _) => AnswerReading::Unjudged(format!(
      "the judge's reply starts with neither PASS nor FAIL: {}",
      text.lines().next().unwrap_or_default().trim()
    )),
    (JudgeReply::Unavailable(reason), _) => AnswerReading::Unjudged(reason.clone()),
    (JudgeReply::Stopped, _) => {
      AnswerReading::Unjudged("the judge's request was stopped".to_owned())
    }
  }
}

fn left_items(text: &str) -> Vec<String> {
  text
    .lines()
    .skip(1)
    .map(|line| line.trim().trim_start_matches(['-', '*', '•']).trim())
    .filter(|line| !line.is_empty())
    .map(str::to_owned)
    .collect()
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_reply_reads_as_done_left_or_unjudged() {
    let text = |reply: &str| JudgeReply::Text(reply.to_owned());
    assert_eq!(
      [
        reading(&text("PASS: the answer reports every item done")),
        reading(&text(
          "FAIL\n- W5: cargo is not on PATH\n\n* W6: DNS failed"
        )),
        reading(&text("FAIL")),
        reading(&text("maybe\nW5")),
        reading(&JudgeReply::Unavailable("429 usage limit".to_owned())),
        reading(&JudgeReply::Stopped),
      ],
      [
        AnswerReading::Done,
        AnswerReading::Left(vec![
          "W5: cargo is not on PATH".to_owned(),
          "W6: DNS failed".to_owned()
        ]),
        AnswerReading::Left(Vec::new()),
        AnswerReading::Unjudged(
          "the judge's reply starts with neither PASS nor FAIL: maybe".to_owned()
        ),
        AnswerReading::Unjudged("429 usage limit".to_owned()),
        AnswerReading::Unjudged("the judge's request was stopped".to_owned()),
      ]
    );
  }
}
