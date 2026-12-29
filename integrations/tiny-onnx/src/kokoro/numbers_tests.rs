use super::*;

fn spell(digits: &str, fraction: &str, form: NumberForm) -> String {
  Number {
    digits: digits.to_owned(),
    fraction: fraction.to_owned(),
    form,
  }
  .words()
  .join(" ")
}

#[test]
fn numbers_read_like_kokoro_js() {
  let spelled = [
    spell("1984", "", NumberForm::Plain),
    spell("1900", "", NumberForm::Plain),
    spell("1905", "", NumberForm::Plain),
    spell("2005", "", NumberForm::Plain),
    spell("2010", "", NumberForm::Plain),
    spell("1984", "", NumberForm::Grouped),
    spell("3", "14", NumberForm::Plain),
    spell("21", "", NumberForm::Ordinal),
    spell("1000000", "", NumberForm::Grouped),
    spell("0", "", NumberForm::Plain),
  ];
  assert_eq!(
    spelled,
    [
      "nineteen eighty four",
      "nineteen hundred",
      "nineteen oh five",
      "two thousand five",
      "twenty ten",
      "one thousand nine hundred eighty four",
      "three point one four",
      "twenty first",
      "one million",
      "zero",
    ]
    .map(str::to_owned)
  );
}
