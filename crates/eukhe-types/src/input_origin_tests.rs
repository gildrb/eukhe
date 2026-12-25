use super::*;

/// The engine's own inputs are hidden from transcripts; a person's
/// words, a `/loop` iteration and a report stay user messages.
#[test]
fn engine_inputs_have_a_hidden_custom_type() {
  let hidden = [
    (
      InputOrigin::Autonomous {
        nudge: AutonomousNudge::Continuation,
      },
      "autonomous_continuation",
    ),
    (
      InputOrigin::Autonomous {
        nudge: AutonomousNudge::GateFailed,
      },
      "autonomous_continuation",
    ),
    (
      InputOrigin::Goal {
        context: GoalContextKind::BudgetLimit,
      },
      "goal_prompt",
    ),
    (InputOrigin::Director, "director_continuation"),
    (InputOrigin::QuotaResume, "quota_resume"),
    (InputOrigin::CompactionResume, "compaction_resume"),
    (InputOrigin::RestartResume, "restart_resume"),
  ];
  for (origin, custom_type) in hidden {
    assert_eq!(origin.hidden_custom_type(), Some(custom_type), "{origin:?}");
  }
  let shown = [
    InputOrigin::User,
    InputOrigin::Loop { iteration: 3 },
    InputOrigin::Report {
      report: Report::Heartbeat {
        schedule: "5m".to_owned(),
        run: 1,
      },
    },
  ];
  for origin in shown {
    assert_eq!(origin.hidden_custom_type(), None, "{origin:?}");
  }
}

#[test]
fn report_body_is_the_text_after_its_rendered_header() {
  let report = Report::ChildExited {
    child: "scout".to_owned(),
    exit: ChildExit::NoReply,
  };
  let text = report.render("Last assistant text: hi");
  assert_eq!(report.body(&text), Ok("Last assistant text: hi"));
  assert_eq!(report.body(&report.render("")), Ok(""));
  assert_eq!(
    report.body("[child-failed child:scout]\n\nboom"),
    Err(ReportTextError {
      header: "[child-exited: no-reply child:scout]".to_owned()
    })
  );
}

/// A report of settled work tells the woken turn to resume the task;
/// a message, a heartbeat, or a cancelled child does not. Its body reads
/// back without the line, also from a text rendered before the line.
#[test]
fn settled_work_reports_resume_the_task() {
  let settled = Report::JobSettled {
    job: JobId::new("cell-1").expect("a header-safe id"),
    status: CellStatus::Ok,
  };
  assert_eq!(
    settled.render("42"),
    "[job-settled job:cell-1 status:ok]\n\nResume your work using the result below.\n\n42"
  );
  assert_eq!(
    settled.render(""),
    "[job-settled job:cell-1 status:ok]\n\nResume your work."
  );
  assert_eq!(settled.body(&settled.render("42")), Ok("42"));
  assert_eq!(settled.body(&settled.render("")), Ok(""));
  assert_eq!(
    settled.body("[job-settled job:cell-1 status:ok]\n\n42"),
    Ok("42")
  );
  let cancelled = Report::ChildExited {
    child: "scout".to_owned(),
    exit: ChildExit::Cancelled,
  };
  assert_eq!(
    cancelled.render("Deleted"),
    "[child-exited: cancelled child:scout]\n\nDeleted"
  );
  let message = Report::AgentMessage {
    from: Kin::Child,
    name: "scout".to_owned(),
  };
  assert_eq!(
    message.render("hi"),
    "[agent-message from child:scout]\n\nhi"
  );
}

/// An agent message reads back typed, and one recorded before senders
/// were typed keeps its kin and its rendered header.
#[test]
fn agent_message_reports_read_back_typed_and_legacy() {
  let read = |json: &str| serde_json::from_str::<Report>(json).expect("a report");
  let typed = Report::AgentMessage {
    from: Kin::Parent,
    name: "lead".to_owned(),
  };
  assert_eq!(
    read(&serde_json::to_string(&typed).expect("serializes")),
    typed
  );
  assert_eq!(
    [
      read(r#"{"report":"agentMessage","sender":"child:scout"}"#),
      read(r#"{"report":"agentMessage","sender":"parent:lead"}"#),
      read(r#"{"report":"agentMessage","sender":"ops"}"#),
    ],
    [
      Report::AgentMessage {
        from: Kin::Child,
        name: "scout".to_owned()
      },
      Report::AgentMessage {
        from: Kin::Parent,
        name: "lead".to_owned()
      },
      Report::AgentMessage {
        from: Kin::User,
        name: "ops".to_owned()
      },
    ]
  );
}
