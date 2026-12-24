use std::time::{Duration, SystemTime, UNIX_EPOCH};

use eukhe_bend::wire::{Reader, WireError, Writer, NAT_MAX};
use eukhe_bend::Entry;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Form {
  Dir { main: bool },
  File,
  Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Seen<'a> {
  pub(crate) name: Option<&'a str>,
  pub(crate) form: Form,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Met {
  Keep,
  Descend,
  Leftover,
  Orphan,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cand {
  Dir,
  Lock,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Probe {
  Held,
  Free,
  Absent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Plan {
  Keep,
  RemoveDir,
  RemoveDirAndLock,
  RemoveFile,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Pick {
  Skip,
  Store(String),
  Legacy(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Obs<'a> {
  pub(crate) seen: Seen<'a>,
  pub(crate) cwd: Option<&'a str>,
  pub(crate) times: Vec<SystemTime>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Row {
  pub(crate) at: usize,
  pub(crate) pick: Pick,
  pub(crate) time: SystemTime,
}

fn put_seen(w: &mut Writer, seen: Seen<'_>) {
  match seen.name {
    Some(name) => w.tag(0).str(name),
    None => w.tag(1),
  };
  match seen.form {
    Form::Dir { main } => w.tag(0).bool(main),
    Form::File => w.tag(1),
    Form::Other => w.tag(2),
  };
}

fn put_seens(w: &mut Writer, seens: &[Seen<'_>]) {
  w.count(seens.len());
  for seen in seens {
    put_seen(w, *seen);
  }
}

fn put_time(w: &mut Writer, time: SystemTime) {
  let since = time.duration_since(UNIX_EPOCH).unwrap_or(Duration::ZERO);
  w.nat(since.as_secs().min(NAT_MAX))
    .nat(u64::from(since.subsec_nanos()));
}

fn put_times(w: &mut Writer, times: &[SystemTime]) {
  w.count(times.len());
  for time in times {
    put_time(w, *time);
  }
}

fn read_time(r: &mut Reader<'_>) -> Result<SystemTime, WireError> {
  let secs = r.nat()?;
  let nanos = r.u32()?;
  Ok(UNIX_EPOCH + Duration::new(secs, nanos))
}

fn read_list<T>(
  r: &mut Reader<'_>,
  mut item: impl FnMut(&mut Reader<'_>) -> Result<T, WireError>,
) -> Result<Vec<T>, WireError> {
  (0..r.count()?).map(|_| item(r)).collect()
}

fn read_pick(r: &mut Reader<'_>) -> Result<Pick, WireError> {
  Ok(match r.tag_of(3, "a pick")? {
    0 => Pick::Skip,
    1 => Pick::Store(r.str()?.to_owned()),
    _ => Pick::Legacy(r.str()?.to_owned()),
  })
}

pub(crate) fn moved(taken: bool) -> bool {
  let mut w = Writer::new();
  w.tag(0).bool(taken);
  Entry::Staging.evaluate(&mut w, |r| Ok(r.tag_of(2, "a publish verdict")? == 0))
}

pub(crate) fn meet(seens: &[Seen<'_>]) -> Vec<Met> {
  let mut w = Writer::new();
  w.tag(1);
  put_seens(&mut w, seens);
  Entry::Staging.evaluate(&mut w, |r| {
    read_list(r, |r| {
      Ok(match r.tag_of(4, "a sweep class")? {
        0 => Met::Keep,
        1 => Met::Descend,
        2 => Met::Leftover,
        _ => Met::Orphan,
      })
    })
  })
}

pub(crate) fn judge(
  cand: Cand,
  probe: Probe,
  now: SystemTime,
  own: SystemTime,
  inner: &[SystemTime],
) -> Plan {
  let mut w = Writer::new();
  w.tag(2)
    .tag(match cand {
      Cand::Dir => 0,
      Cand::Lock => 1,
    })
    .tag(match probe {
      Probe::Held => 0,
      Probe::Free => 1,
      Probe::Absent => 2,
    });
  put_time(&mut w, now);
  put_time(&mut w, own);
  put_times(&mut w, inner);
  Entry::Staging.evaluate(&mut w, |r| {
    Ok(match r.tag_of(4, "a sweep plan")? {
      0 => Plan::Keep,
      1 => Plan::RemoveDir,
      2 => Plan::RemoveDirAndLock,
      _ => Plan::RemoveFile,
    })
  })
}

pub(crate) fn scan(seens: &[Seen<'_>]) -> Vec<Pick> {
  let mut w = Writer::new();
  w.tag(3);
  put_seens(&mut w, seens);
  Entry::Staging.evaluate(&mut w, |r| read_list(r, read_pick))
}

pub(crate) fn rows(obs: &[Obs<'_>]) -> Vec<Row> {
  let mut w = Writer::new();
  w.tag(4).count(obs.len());
  for entry in obs {
    put_seen(&mut w, entry.seen);
    w.optional(entry.cwd, Writer::str);
    put_times(&mut w, &entry.times);
  }
  Entry::Staging.evaluate(&mut w, |r| {
    read_list(r, |r| {
      Ok(Row {
        at: r.count()?,
        pick: read_pick(r)?,
        time: read_time(r)?,
      })
    })
  })
}

#[cfg(test)]
mod tests {
  use std::time::{Duration, UNIX_EPOCH};

  use super::{judge, meet, moved, rows, scan, Cand, Form, Met, Obs, Pick, Plan, Probe, Row, Seen};

  #[test]
  fn the_staging_rule_runs_as_the_compiled_core() {
    assert!(moved(false));
    assert!(!moved(true));
    let leftover = ".s1.import-0123456789abcdef0123456789abcdef";
    let seens = [
      Seen {
        name: Some(leftover),
        form: Form::Dir { main: false },
      },
      Seen {
        name: Some("session-1"),
        form: Form::Dir { main: false },
      },
      Seen {
        name: Some("s2"),
        form: Form::Dir { main: true },
      },
    ];
    assert_eq!(meet(&seens), [Met::Leftover, Met::Descend, Met::Keep]);
    let time = |secs| UNIX_EPOCH + Duration::from_secs(secs);
    assert_eq!(
      judge(
        Cand::Dir,
        Probe::Free,
        time(200_000),
        time(113_600),
        &[time(50_000)]
      ),
      Plan::RemoveDirAndLock
    );
    assert_eq!(
      scan(&[
        Seen {
          name: Some("durable-1"),
          form: Form::Dir { main: true },
        },
        Seen {
          name: Some("legacy-1.jsonl"),
          form: Form::File,
        },
      ]),
      [
        Pick::Store("durable-1".to_owned()),
        Pick::Legacy("legacy-1".to_owned())
      ]
    );
    let newer = UNIX_EPOCH + Duration::new(30, 5);
    assert_eq!(
      rows(&[Obs {
        seen: Seen {
          name: Some("a"),
          form: Form::Dir { main: true },
        },
        cwd: Some("/p"),
        times: vec![time(10), newer],
      }]),
      [Row {
        at: 0,
        pick: Pick::Store("a".to_owned()),
        time: newer,
      }]
    );
  }
}
