use super::{
  lock, parse_attachment_display, parse_sent_agent_message, ActiveExecution, Arc, Event,
  ExecuteStatus, Guarded, Inner, KernelBashCommands, KernelError, OutputSink, StreamName, Value,
  AGENT_MESSAGE_DISPLAY_MIME, ATTACHMENT_DISPLAY_MIME, BASH_ACTIVITY_DISPLAY_MIME,
  BASH_COMMAND_DISPLAY_MIME, MAX_ATTACHMENT_DATA_CHARS, MAX_BACKGROUND_OUTPUT_CHARS,
};

const CELL_OUTPUT_LIMIT: usize = 32 * 1024 * 1024;

impl super::ExecBuffers {
  fn output_limit(&mut self, kind: &str) {
    self.status = ExecuteStatus::Error;
    self.error.get_or_insert_with(|| {
      let message =
        format!("{kind} exceeds 32 MiB per cell; return a smaller value or save it to a file");
      KernelError {
        ename: "OutputLimitError".to_owned(),
        traceback: vec![message.clone()],
        evalue: message,
      }
    });
  }

  fn accept_result(&mut self, text: &str) -> bool {
    if self.error.is_some() {
      return false;
    }
    if text.len() > CELL_OUTPUT_LIMIT - self.result_bytes {
      self.result = None;
      self.output_limit("Expression result");
      return false;
    }
    self.result_bytes += text.len();
    true
  }

  fn accept_attachment(&mut self, payload: &Value) -> bool {
    let bytes = ["mime_type", "path", "data"]
      .into_iter()
      .filter_map(|field| payload.get(field)?.as_str())
      .map(str::len)
      .sum::<usize>()
      + std::mem::size_of::<super::KernelAttachment>();
    if bytes > CELL_OUTPUT_LIMIT - self.attachment_bytes {
      self.output_limit("Attachment output");
      return false;
    }
    self.attachment_bytes += bytes;
    true
  }
}

pub(super) enum PreparedEvent {
  Event(Event),
  HostRequest(super::host_requests::PreparedHostRequestTask),
}

impl Inner {
  pub(super) fn prepare_event(
    self: &Arc<Self>,
    event: Event,
    attribution: super::host_requests::HostAttribution,
  ) -> PreparedEvent {
    match event {
      Event::HostRequest { id, data, origin }
        if data.get("type").and_then(Value::as_str) == Some("jobs.wait") =>
      {
        PreparedEvent::HostRequest(self.prepare_host_request_task(id, data, origin, attribution))
      }
      event => PreparedEvent::Event(event),
    }
  }

  pub(super) async fn handle_prepared_event(self: &Arc<Self>, event: PreparedEvent) {
    match event {
      PreparedEvent::Event(event) => self.handle_event(event).await,
      PreparedEvent::HostRequest(task) => self.start_prepared_host_request(task),
    }
  }

  fn execution_for(&self, id: Option<&str>) -> Option<Arc<ActiveExecution>> {
    lock(&self.guarded).execution_for(id)
  }

  pub(crate) async fn handle_event(self: &Arc<Self>, event: Event) {
    match event {
      Event::Display { id, ref data } => {
        if let Some(activity) = data.get(BASH_ACTIVITY_DISPLAY_MIME) {
          let Some(obj) = activity.as_object() else {
            return;
          };
          let activity_id = obj.get("id").and_then(Value::as_str).unwrap_or_default();
          let pid = obj.get("pid").and_then(Value::as_i64).unwrap_or_default();
          let Some(active) = obj.get("active").and_then(Value::as_bool) else {
            return;
          };
          if activity_id.len() == 32
            && activity_id.chars().all(|c| c.is_ascii_hexdigit())
            && pid > 0
          {
            let mut settled = false;
            {
              let mut g = lock(&self.guarded);
              if active {
                g.background_bash_handles
                  .entry(activity_id.to_string())
                  .or_insert(pid as i32);
              } else if g.background_bash_handles.get(activity_id) == Some(&(pid as i32)) {
                g.background_bash_handles.remove(activity_id);
                settled = g.background_bash_handles.is_empty();
              }
            }
            if settled {
              self.notify_background_work_settled();
            }
          }
          return;
        }
        self.dispatch_display(id.as_deref(), data).await;
      }
      Event::Ready { protocol } => {
        if let Some(tx) = lock(&self.guarded).ready_tx.take() {
          let _ = tx.send(Ok(protocol));
        }
      }
      Event::HostRequest { id, data, origin } => self.start_host_request(id, data, origin),
      Event::Stdout { id, text } => {
        self
          .route_stream(id.as_deref(), StreamName::Stdout, text)
          .await;
      }
      Event::Stderr { id, text } => {
        self
          .route_stream(id.as_deref(), StreamName::Stderr, text)
          .await;
      }
      Event::Result { id, text } => {
        if let Some(execution) = self.execution_for(Some(&id)) {
          let (on_result, first) = {
            let mut buffers = lock(&execution.buffers);
            let first = buffers.result_bytes == 0;
            if !buffers.accept_result(&text) {
              return;
            }
            let Some(on_result) = &execution.opts.on_result else {
              match &mut buffers.result {
                Some(result) => result.push_str(&text),
                None => buffers.result = Some(text),
              }
              return;
            };
            (on_result, first)
          };
          on_result(text, first).await;
        }
      }
      Event::Error {
        id,
        ename,
        evalue,
        traceback,
      } => {
        if let Some(execution) = self.execution_for(id.as_deref()) {
          let mut buffers = lock(&execution.buffers);
          buffers.error = Some(KernelError {
            ename,
            evalue,
            traceback,
          });
          buffers.status = ExecuteStatus::Error;
        } else if id.is_none() {
          self.append_diagnostic(&format!("protocol error: {evalue}"));
        }
      }
      Event::Done { id, fields } => {
        if let Some(waiter) = lock(&self.guarded).lane_waiters.remove(&id) {
          let _ = waiter.send(fields);
          return;
        }
        if let Some(execution) = self.execution_for(Some(&id)) {
          {
            let mut buffers = lock(&execution.buffers);
            if !super::reply_succeeded(&fields) && buffers.status == ExecuteStatus::Ok {
              buffers.status = ExecuteStatus::Error;
              buffers.error =
                fields
                  .get("reason")
                  .and_then(Value::as_str)
                  .map(|reason| KernelError {
                    ename: "KernelError".to_string(),
                    evalue: reason.to_string(),
                    traceback: Vec::new(),
                  });
            }
            buffers.done_fields = Some(fields);
          }
          self.finish_active_execution(&execution);
          return;
        }
        let waiter = lock(&self.guarded).pending_done_waiters.remove(&id);
        if let Some(tx) = waiter {
          let _ = tx.send(());
        }
      }
    }
  }

  async fn route_stream(&self, id: Option<&str>, stream: StreamName, text: String) {
    self
      .stream_bytes
      .fetch_add(text.len() as u64, std::sync::atomic::Ordering::Relaxed);
    let execution = {
      let mut g = lock(&self.guarded);
      if let Some(execution) = g.execution_for(id) {
        Some(execution)
      } else {
        g.background.append(&text, MAX_BACKGROUND_OUTPUT_CHARS);
        None
      }
    };
    if let Some(execution) = execution {
      execution.emit(stream, text).await;
    }
  }

  async fn dispatch_display(&self, id: Option<&str>, data: &Value) {
    let Some(execution) = self.execution_for(id) else {
      self.dispatch_late_sent_agent_message(id, data);
      return;
    };
    let settled = lock(&execution.buffers).settled;
    if settled && self.dispatch_late_sent_agent_message(id, data) {
      return;
    }
    let attachment = match data
      .get(ATTACHMENT_DISPLAY_MIME)
      .filter(|payload| lock(&execution.buffers).accept_attachment(payload))
      .and_then(parse_attachment_display)
    {
      Some(Err(_)) => {
        lock(&execution.buffers).status = ExecuteStatus::Error;
        execution
          .emit(
            StreamName::Stderr,
            format!("attachment dropped: exceeds {MAX_ATTACHMENT_DATA_CHARS} base64 chars\n"),
          )
          .await;
        None
      }
      Some(Ok(attachment)) => Some(attachment),
      None => None,
    };
    let mut buffers = lock(&execution.buffers);
    if let Some(attachment) = attachment {
      buffers.attachments.push(attachment);
    }
    if let Some(message) = data
      .get(AGENT_MESSAGE_DISPLAY_MIME)
      .and_then(parse_sent_agent_message)
    {
      buffers.sent_agent_messages.push(message);
    }
    if let Some(payload) = data.get(BASH_COMMAND_DISPLAY_MIME) {
      if let (Some(command), Some(lines)) = (
        payload.get("command").and_then(Value::as_str),
        payload
          .get("lines")
          .and_then(Value::as_u64)
          .and_then(|lines| usize::try_from(lines).ok()),
      ) {
        let bash = buffers
          .bash_commands
          .get_or_insert_with(|| KernelBashCommands {
            first: command.to_string(),
            count: 0,
            lines: 0,
          });
        bash.count += 1;
        bash.lines += lines;
      }
    }
  }
}

impl Guarded {
  fn execution_for(&self, id: Option<&str>) -> Option<Arc<ActiveExecution>> {
    self
      .active_execution
      .as_ref()
      .filter(|execution| Some(execution.request_id.as_str()) == id)
      .cloned()
  }
}

impl ActiveExecution {
  async fn emit(&self, stream: StreamName, text: String) {
    match &self.opts.output {
      OutputSink::Retain => {
        let mut buffers = lock(&self.buffers);
        if buffers.error.is_some() {
          return;
        }
        if text.len() > CELL_OUTPUT_LIMIT - buffers.stdout.len() - buffers.stderr.len() {
          buffers.output_limit("Retained console output");
          return;
        }
        match stream {
          StreamName::Stdout => buffers.stdout.push_str(&text),
          StreamName::Stderr => buffers.stderr.push_str(&text),
        }
      }
      OutputSink::Forward(on_stream) => on_stream(text, stream).await,
    }
  }
}

#[cfg(test)]
#[path = "events_tests.rs"]
mod tests;
