use std::collections::VecDeque;
use std::sync::{Mutex, PoisonError};

use eukhe_chord::context::Context;
use eukhe_core::acceptance::{Judge, JudgeReply, JudgeRequest};
use futures::future::BoxFuture;
use futures::FutureExt;

pub(super) struct ScriptedJudge(Result<Mutex<VecDeque<String>>, serde_json::Error>);

impl ScriptedJudge {
  pub(super) fn from_script(script: &str) -> Self {
    #[derive(serde::Deserialize)]
    struct Script {
      judge: VecDeque<String>,
    }

    Self(serde_json::from_str::<Script>(script).map(|script| Mutex::new(script.judge)))
  }
}

impl Judge for ScriptedJudge {
  fn judge(&self, _request: JudgeRequest, _cx: &Context) -> BoxFuture<'_, JudgeReply> {
    let reply = match &self.0 {
      Err(error) => JudgeReply::Unavailable(format!("invalid faux judge script: {error}")),
      Ok(replies) => replies
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .pop_front()
        .map_or_else(
          || JudgeReply::Unavailable("the faux script's judge replies ran out".to_owned()),
          JudgeReply::Text,
        ),
    };
    futures::future::ready(reply).boxed()
  }
}
