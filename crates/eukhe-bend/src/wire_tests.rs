use super::*;

#[test]
fn writes_the_grammar_examples() {
  let s = Writer::new()
    .str("héllo")
    .nat(3)
    .count(2)
    .str("a")
    .str("bc")
    .some()
    .u32(7)
    .bool(true)
    .finish();
  assert_eq!(s, Ok("5,héllo3,2,1,a2,bc1,7,T".to_string()));
  assert_eq!(Writer::new().nat(0).finish(), Ok("0,".to_string()));
}

#[test]
fn reads_what_it_writes() {
  let s = Writer::new()
    .nat(NAT_MAX)
    .u32(u32::MAX)
    .bool(false)
    .str("日本 🦀")
    .str("")
    .none()
    .finish()
    .unwrap_or_default();
  let mut r = Reader::new(&s);
  assert_eq!(r.nat(), Ok(NAT_MAX));
  assert_eq!(r.u32(), Ok(u32::MAX));
  assert_eq!(r.bool(), Ok(false));
  assert_eq!(r.str(), Ok("日本 🦀"));
  assert_eq!(r.str(), Ok(""));
  assert_eq!(r.maybe(), Ok(false));
  assert_eq!(r.end(), Ok(()));
}

#[test]
fn refuses_a_nat_above_the_bound() {
  assert_eq!(
    Writer::new().nat(NAT_MAX + 1).str("x").finish(),
    Err(WireError::NatTooLarge(NAT_MAX + 1))
  );
  let long = "x".repeat(STR_MAX + 1);
  assert_eq!(
    Writer::new().str(&long).finish(),
    Err(WireError::StrTooLong(STR_MAX + 1))
  );
}

#[test]
fn failed_request_leaves_no_bytes_in_the_next_one() {
  let mut writer = Writer::new();
  let failed = writer
    .bool(true)
    .nat(NAT_MAX + 1)
    .nat(NAT_MAX + 2)
    .str("tail")
    .finish();
  assert_eq!(failed, Err(WireError::NatTooLarge(NAT_MAX + 1)));
  assert_eq!(writer.str("ok").finish(), Ok("2,ok".to_owned()));
}

#[test]
fn every_malformed_value_is_an_error() {
  for bad in ["", "01,", "12", ",", "100000000000000,", "x,", "-1,"] {
    assert!(Reader::new(bad).nat().is_err(), "{bad:?}");
  }
  assert!(Reader::new("4294967296,").u32().is_err());
  assert!(Reader::new("t").bool().is_err());
  assert!(Reader::new("3,ab").str().is_err());
  assert!(Reader::new("2,").maybe().is_err());
  assert_eq!(Reader::new("0,x").str().map(str::len), Ok(0));
  let mut r = Reader::new("1,x");
  assert_eq!(r.nat(), Ok(1));
  assert_eq!(r.end(), Err(WireError::Trailing { at: 2 }));
}

#[test]
fn the_error_form_is_rejected() {
  assert_eq!(
    Reader::reply("E unknown entry").map(|_| ()),
    Err(WireError::Rejected("unknown entry".to_string()))
  );
  assert!(Reader::reply("5,hello").is_ok());
}

/// Rust-written values cross the real call and Bend writes them back
/// byte for byte (`bend/ffi_wire.bend`): the two sides read one grammar.
#[test]
fn bend_reads_back_what_rust_writes() {
  let cases: [(u64, u32, bool, &str, &[u64]); 4] = [
    (0, 0, false, "", &[]),
    (42, 7, true, "héllo", &[1, 22, 333]),
    (NAT_MAX, u32::MAX, false, "日本 🦀 \"q\",E", &[NAT_MAX, 0]),
    (10, 4_000_000_000, true, "0,1,", &[9; 20]),
  ];
  for (n, x, b, s, xs) in cases {
    let mut w = Writer::new();
    w.nat(n).u32(x).bool(b).str(s).count(xs.len());
    for &item in xs {
      w.nat(item);
    }
    let request = w.finish().expect("every value fits");
    let reply = crate::call(crate::Entry::Wire, &request).expect("the core answers");
    assert_eq!(reply, request);
    let mut r = Reader::reply(&reply).expect("a value, not the error form");
    assert_eq!(
      (r.nat(), r.u32(), r.bool(), r.str()),
      (Ok(n), Ok(x), Ok(b), Ok(s))
    );
  }
}

/// Bend refuses what the grammar refuses: every malformed request
/// answers the error form, never a value.
#[test]
fn bend_refuses_malformed_requests() {
  for bad in [
    "",
    "01,0,T0,0,",
    "1,4294967296,T0,0,",
    "1,1,X0,0,",
    "1,1,T3,ab0,",
    "1,1,T0,2,1,",
    "1,1,T0,0,x",
    "100000000000000,1,T0,0,",
  ] {
    let reply = crate::call(crate::Entry::Wire, bad).expect("the core answers");
    assert_eq!(
      Reader::reply(&reply).map(|_| ()),
      Err(WireError::Rejected("malformed wire request".to_string())),
      "{bad:?}"
    );
  }
}
