use eukhe_bend::wire::Writer;
use eukhe_bend::Entry;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Plan {
  Keep { taken: bool },
  Clash,
  Take,
  Drop,
}

pub(super) fn plan<T: PartialEq>(parent: Option<&T>, base: Option<&T>, child: Option<&T>) -> Plan {
  let contents = [parent, base, child];
  let mut request = Writer::new();
  for (index, content) in contents.iter().enumerate() {
    if let Some(content) = content {
      {
        let first = contents[..index]
          .iter()
          .position(|earlier| *earlier == Some(*content))
          .unwrap_or(index);
        request.some().nat(first as u64)
      }
    } else {
      request.none()
    };
  }
  Entry::Sandbox.evaluate(&mut request, |reader| {
    Ok(match reader.tag_of(4, "a hand-back plan")? {
      0 => Plan::Keep {
        taken: reader.bool()?,
      },
      1 => Plan::Clash,
      2 => Plan::Take,
      _ => Plan::Drop,
    })
  })
}
