use crate::wire::Writer;
use crate::{Entry, Error};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
  Ascending,
  Descending,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum After {
  Absent,
  NotSafe,
  Safe,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
  Absent,
  Ascending,
  Descending,
  Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cursor {
  pub after: After,
  pub mark: Mark,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Start {
  Begin { order: Order, after: bool },
  Refused(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Id {
  Absent,
  After,
  Refused(String),
}

fn put_after(request: &mut Writer, after: After) {
  request.tag(after as u32);
}

fn put_order(request: &mut Writer, order: Order) {
  request.tag(order as u32);
}

/// # Errors
pub fn start(
  asked: Option<Order>,
  cursor: Option<Cursor>,
  fallback: Order,
) -> Result<Start, Error> {
  let mut request = Writer::new();
  request.tag(0);
  match asked {
    None => request.tag(0),
    Some(Order::Ascending) => request.tag(1),
    Some(Order::Descending) => request.tag(2),
  };
  request.optional(cursor, |request, Cursor { after, mark }| {
    put_after(request, after);
    request.tag(mark as u32)
  });
  put_order(&mut request, fallback);
  Entry::Scan.query(&mut request, |reply| {
    Ok(match reply.tag_of(2, "a scan start")? {
      0 => {
        let order = reply.choice("an order", &[Order::Ascending, Order::Descending])?;
        Start::Begin {
          order,
          after: reply.bool()?,
        }
      }
      _ => Start::Refused(reply.str()?.to_string()),
    })
  })
}

/// # Errors
pub fn cursor_id(after: Option<After>) -> Result<Id, Error> {
  let mut request = Writer::new();
  request.tag(1);
  request.optional(after, |request, after| {
    put_after(request, after);
    request
  });
  Entry::Scan.query(&mut request, |reply| {
    Ok(match reply.tag_of(3, "a cursor id")? {
      0 => Id::Absent,
      1 => Id::After,
      _ => Id::Refused(reply.str()?.to_string()),
    })
  })
}

#[cfg(test)]
mod tests {
  use super::{cursor_id, start, After, Cursor, Id, Mark, Order, Start};

  #[test]
  fn the_codec_carries_each_question_through_the_core() {
    assert_eq!(
      start(
        Some(Order::Descending),
        Some(Cursor {
          after: After::Safe,
          mark: Mark::Ascending
        }),
        Order::Ascending
      )
      .unwrap(),
      Start::Refused(
        "The cursor continues a ascending scan; the query asks for descending".to_string()
      )
    );
    assert_eq!(
      start(None, None, Order::Descending).unwrap(),
      Start::Begin {
        order: Order::Descending,
        after: false
      }
    );
    assert_eq!(cursor_id(Some(After::Safe)).unwrap(), Id::After);
  }
}
