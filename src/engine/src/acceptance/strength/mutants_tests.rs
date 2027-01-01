use super::*;

fn changes(path: &str, line: &str) -> Vec<String> {
  of_line(
    Lang::of(path, line).expect("source language"),
    path,
    1,
    line,
  )
  .into_iter()
  .map(|mutant| format!("{} => {}", mutant.change, mutant.text))
  .collect()
}

#[test]
fn each_language_breaks_its_code_and_never_its_strings_or_comments() {
  assert_eq!(
    changes(
      "src/lib.rs",
      "    if a < b && !done { total += 1; } // a < b"
    ),
    [
      "`<` to `<=` =>     if a <= b && !done { total += 1; } // a < b",
      "`&&` to `||` =>     if a < b || !done { total += 1; } // a < b",
      "`1` to `2` =>     if a < b && !done { total += 2; } // a < b",
      "`!` dropped =>     if a < b && done { total += 1; } // a < b",
    ]
  );
  assert_eq!(
    changes("app.py", "    return n > 0 and not seen  # n > 0"),
    [
      "`>` to `>=` =>     return n >= 0 and not seen  # n > 0",
      "`and` to `or` =>     return n > 0 or not seen  # n > 0",
      "`0` to `1` =>     return n > 1 and not seen  # n > 0",
      "`not` dropped =>     return n > 0 and seen  # n > 0",
    ]
  );
  assert_eq!(
    changes("app.py", "    total = total + price"),
    [
      "`+` to `-` =>     total = total - price",
      "line dropped =>     pass",
    ]
  );
  assert_eq!(
    changes("app.py", "    x = (not"),
    ["`not` dropped =>     x = (", "line dropped =>     pass",]
  );
  assert_eq!(
    changes("app.py", "    return not(x)"),
    ["`not` dropped =>     return (x)"]
  );
  assert_eq!(
    changes("x.ts", "  log(\"a < b\", a === b);"),
    [
      "`===` to `!==` =>   log(\"a < b\", a !== b);",
      "line dropped => ",
    ]
  );
  assert_eq!(
    changes("bend/f.bend", "      Nat.is_le(a, 3n) => True{}"),
    [
      "`True{}` to `False{}` =>       Nat.is_le(a, 3n) => False{}",
      "`is_le` to `is_lt` =>       Nat.is_lt(a, 3n) => True{}",
      "`3` to `4` =>       Nat.is_le(a, 4n) => True{}",
    ]
  );
  assert_eq!(changes("src/lib.rs", "// a < b").len(), 0);
  assert_eq!(
    changes("src/lib.rs", "fn f<'a>(x: &'a str) -> Vec<u8> {").len(),
    0
  );
}

#[test]
fn a_sample_takes_one_break_of_each_line_in_turn() {
  let line = |line, change: &str| Mutant {
    path: "a.py".to_owned(),
    line,
    text: String::new(),
    change: change.to_owned(),
  };
  let sample = |seed| {
    let mut sample = Sample::default();
    sample.add(vec![line(1, "a"), line(1, "b")], seed);
    sample.add(vec![line(2, "c")], seed);
    sample.add(vec![line(3, "d"), line(3, "e")], seed);
    sample.finish()
  };
  assert_eq!(
    &sample(0)[..4],
    vec![line(1, "a"), line(2, "c"), line(3, "d"), line(1, "b")]
  );
  assert_eq!(
    &sample(1)[..3],
    vec![line(1, "b"), line(2, "c"), line(3, "e")]
  );
}
