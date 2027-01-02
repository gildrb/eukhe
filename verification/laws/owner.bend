import Base
import ../bend/owner.bend as O
import ../bend/ffi_owner.bend as F
import ../bend/once.bend as Once

law owner_probe_write_landed:
  for clean: Bool
  {O.probe(O.KindWrite{}, True{}, clean) == Once.Landed{} : Once.Seen}

law owner_probe_write_clean:
  {O.probe(O.KindWrite{}, False{}, True{}) == Once.Clean{} : Once.Seen}

law owner_probe_git_unlanded:
  for clean: Bool
  {O.probe(O.KindGit{}, False{}, clean) == Once.Dark{} : Once.Seen}

law owner_restart_landed_adopts:
  for +kind: O.OKind
  for +mode: O.Mode
  for +stored: Bool
  for +current: Bool
  for clean: Bool
  {O.restart(kind, mode, stored, current, True{}, clean) == Once.Adopt{} : Once.Verdict}

law owner_restart_edit_old_resumes:
  for +stored: Bool
  for +current: Bool
  {O.restart(O.KindEdit{}, O.ModeResume{}, stored, current, False{}, True{}) == Once.Launch{} : Once.Verdict}

law owner_restart_edit_dark_does_not_launch:
  for +stored: Bool
  for +current: Bool
  {O.restart(O.KindEdit{}, O.ModeResume{}, stored, current, False{}, False{}) == Once.Interrupt{} : Once.Verdict}

law owner_restart_write_dark_safe_launches:
  {O.restart(O.KindWrite{}, O.ModeResume{}, True{}, True{}, False{}, False{}) == Once.Launch{} : Once.Verdict}

law owner_restart_write_dark_unsafe_stored:
  for +current: Bool
  {O.restart(O.KindWrite{}, O.ModeResume{}, False{}, current, False{}, False{}) == Once.Interrupt{} : Once.Verdict}

law owner_restart_write_dark_unsafe_current:
  {O.restart(O.KindWrite{}, O.ModeResume{}, True{}, False{}, False{}, False{}) == Once.Interrupt{} : Once.Verdict}

law owner_job_exit_ran:
  for +mode: O.Mode
  {O.job(mode, True{}) == O.JobRan{} : O.JobAction}

law owner_job_no_exit_resume:
  {O.job(O.ModeResume{}, False{}) == O.JobNotRun{O.CauseNotRepeatSafe{}} : O.JobAction}

law owner_job_no_exit_stop:
  {O.job(O.ModeStop{}, False{}) == O.JobNotRun{O.CauseRunStopped{}} : O.JobAction}

law owner_spawn_reuses_spawned:
  for +done: Bool
  for +resident: Bool
  for +saved: Bool
  {O.spawn(True{}, done, resident, saved) == O.ReuseSpawn{} : O.SpawnAction}

law owner_spawn_rejects_done_without_session:
  for +resident: Bool
  for +saved: Bool
  {O.spawn(False{}, True{}, resident, saved) == O.RejectSpawn{} : O.SpawnAction}

law owner_spawn_reuses_resident:
  for +saved: Bool
  {O.spawn(False{}, False{}, True{}, saved) == O.ReuseSpawn{} : O.SpawnAction}

law owner_spawn_opens_saved:
  {O.spawn(False{}, False{}, False{}, True{}) == O.OpenSaved{} : O.SpawnAction}

law owner_spawn_creates_fresh:
  {O.spawn(False{}, False{}, False{}, False{}) == O.CreateSpawn{} : O.SpawnAction}

law owner_queue_aborted_continues:
  {O.queue(O.QueueAborted{}) == O.ContinueQueue{} : O.QueueAction}

law owner_queue_already_placed_reject:
  {O.queue(O.QueueAlreadyPlaced{}) == O.RejectQueue{} : O.QueueAction}

law owner_queue_settled_reject:
  {O.queue(O.QueueSettled{}) == O.RejectQueue{} : O.QueueAction}

law owner_queue_not_found_reject:
  {O.queue(O.QueueNotFound{}) == O.RejectQueue{} : O.QueueAction}

law owner_entry_smoke:
  {[F.ffi("0,0,1,0,"), F.ffi("2,0,1,"), F.ffi("3,0,0,0,1,"), F.ffi("4,1,")] == ["1,", "0,0,", "1,", "1,"] : List<&2, String>}
