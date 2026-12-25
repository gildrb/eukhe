use super::*;

#[test]
fn a_job_id_is_a_header_safe_value() {
  assert_eq!(
    JobId::new("cell-1a2b").map(String::from),
    Ok("cell-1a2b".to_owned())
  );
  for bad in ["", "a b", "a:b", "a,b", "[a", "a]", "a\nb"] {
    assert!(JobId::new(bad).is_err(), "{bad:?}");
  }
  assert!(serde_json::from_str::<JobId>("\"a:b\"").is_err());
}

#[test]
fn a_settled_cell_reports_its_job_and_status() {
  let settled = JobSettled::Cell {
    job: JobId::new("cell-1a2b").expect("id"),
    status: CellStatus::Killed,
    output: "partial".to_owned(),
  };
  assert_eq!(
            settled.report().render("partial"),
            "[job-settled job:cell-1a2b status:killed]\n\nResume your work using the result below.\n\npartial"
        );
  assert_eq!(
    serde_json::to_value(&settled).expect("encodes"),
    serde_json::json!({
        "kind": "cell",
        "job": "cell-1a2b",
        "status": "killed",
        "output": "partial",
    })
  );
}

#[test]
fn a_settled_bash_command_keeps_the_bash_done_report() {
  let settled = JobSettled::Bash {
    pid: 7,
    command: "sleep 1".to_owned(),
    exit_code: 2,
    stopped_by: None,
  };
  assert_eq!(settled.report().header(), "[bash-done pid:7 exit:2]");
}
