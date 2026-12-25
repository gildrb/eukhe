use super::*;

#[tokio::test]
async fn a_line_over_the_limit_is_skipped_and_the_next_one_read() {
  let mut input: &[u8] = b"short\r\nxxxxxxxxxxxxxxxxxxxx\nnext\nlast";
  let mut lines = Vec::new();
  loop {
    let line = read_line(&mut input, 10).await.unwrap();
    let end = line == Line::End;
    lines.push(line);
    if end {
      break;
    }
  }
  assert_eq!(
    lines,
    vec![
      Line::Text("short".to_owned()),
      Line::TooLong,
      Line::Text("next".to_owned()),
      Line::Text("last".to_owned()),
      Line::End,
    ]
  );
}

#[tokio::test]
async fn line_boundaries_hold_across_small_buffer_chunks() {
  let input = b"ab\r\n\xffxxxx\n\nz\r\r\nlong";
  let mut reader = tokio::io::BufReader::with_capacity(2, &input[..]);
  assert_eq!(
    read_line(&mut reader, 3).await.unwrap(),
    Line::Text("ab".to_owned())
  );
  assert_eq!(read_line(&mut reader, 3).await.unwrap(), Line::TooLong);
  assert_eq!(
    read_line(&mut reader, 3).await.unwrap(),
    Line::Text(String::new())
  );
  assert_eq!(
    read_line(&mut reader, 3).await.unwrap(),
    Line::Text("z\r".to_owned())
  );
  assert_eq!(read_line(&mut reader, 3).await.unwrap(), Line::TooLong);
  assert_eq!(read_line(&mut reader, 3).await.unwrap(), Line::End);
}
