use serde_json::json;

use super::*;

#[test]
fn parses_like_json_parse() {
  assert_eq!(
    parse(" {\"b\":1,\"1\":2.0,\"a\":[true,null,-0]} ").unwrap(),
    json!({"1": 2, "b": 1, "a": [true, null, 0]})
  );
  assert_eq!(parse("\"\\ud83d\\ude48\"").unwrap(), json!("🙈"));
  assert_eq!(parse("\"\\ud800x\"").unwrap(), json!("\u{FFFD}x"));
  assert_eq!(parse("1e400").unwrap(), JsonValue::Null);
  assert_eq!(parse("{\"a\":1,\"a\":2}").unwrap(), json!({"a": 2}));
}

/// `(input, message)`: messages captured from node v26 `JSON.parse(input)`.
const NODE_V26_ERRORS: &[(&str, &str)] = &[
  ("", "Unexpected end of JSON input"),
  (" ", "Unexpected end of JSON input"),
  ("\n\r\t ", "Unexpected end of JSON input"),
  ("x", "Unexpected token 'x', \"x\" is not valid JSON"),
  (
    "<html>Forbidden",
    "Unexpected token '<', \"<html>Forbidden\" is not valid JSON",
  ),
  (
    "{\"a\":1",
    "Expected ',' or '}' after property value in JSON at position 6 (line 1 column 7)",
  ),
  ("undefined", "\"undefined\" is not valid JSON"),
  ("NaN", "\"NaN\" is not valid JSON"),
  ("Infinity", "\"Infinity\" is not valid JSON"),
  ("[object Object]", "\"[object Object]\" is not valid JSON"),
  ("nul", "Unexpected end of JSON input"),
  ("tru", "Unexpected end of JSON input"),
  ("nulL", "Unexpected token 'L', \"nulL\" is not valid JSON"),
  ("tx", "Unexpected token 'x', \"tx\" is not valid JSON"),
  ("[nul]", "Unexpected token ']', \"[nul]\" is not valid JSON"),
  (
    "{\"a\":t}",
    "Unexpected token '}', \"{\"a\":t}\" is not valid JSON",
  ),
  ("+1", "Unexpected token '+', \"+1\" is not valid JSON"),
  (".5", "Unexpected token '.', \".5\" is not valid JSON"),
  (",", "Unexpected token ',', \",\" is not valid JSON"),
  ("[1,]", "Unexpected token ']', \"[1,]\" is not valid JSON"),
  (
    "[1,,2]",
    "Unexpected token ',', \"[1,,2]\" is not valid JSON",
  ),
  (
    "{\"a\":{\"b\":}}",
    "Unexpected token '}', \"{\"a\":{\"b\":}}\" is not valid JSON",
  ),
  (
    "-",
    "No number after minus sign in JSON at position 1 (line 1 column 2)",
  ),
  (
    "-a",
    "No number after minus sign in JSON at position 1 (line 1 column 2)",
  ),
  (
    "[-]",
    "No number after minus sign in JSON at position 2 (line 1 column 3)",
  ),
  (
    "-Infinity",
    "No number after minus sign in JSON at position 1 (line 1 column 2)",
  ),
  (
    "01",
    "Unexpected number in JSON at position 1 (line 1 column 2)",
  ),
  (
    "-01",
    "Unexpected number in JSON at position 2 (line 1 column 3)",
  ),
  (
    "[00]",
    "Unexpected number in JSON at position 2 (line 1 column 3)",
  ),
  (
    "1.",
    "Unterminated fractional number in JSON at position 2 (line 1 column 3)",
  ),
  (
    "[1.a]",
    "Unterminated fractional number in JSON at position 3 (line 1 column 4)",
  ),
  (
    "1e",
    "Exponent part is missing a number in JSON at position 2 (line 1 column 3)",
  ),
  (
    "1e+",
    "Exponent part is missing a number in JSON at position 3 (line 1 column 4)",
  ),
  (
    "[1E-x]",
    "Exponent part is missing a number in JSON at position 4 (line 1 column 5)",
  ),
  (
    "{",
    "Expected property name or '}' in JSON at position 1 (line 1 column 2)",
  ),
  (
    "{,}",
    "Expected property name or '}' in JSON at position 1 (line 1 column 2)",
  ),
  (
    "{1:2}",
    "Expected property name or '}' in JSON at position 1 (line 1 column 2)",
  ),
  (
    "{\"a\":1,}",
    "Expected double-quoted property name in JSON at position 7 (line 1 column 8)",
  ),
  (
    "{\"a\":1,",
    "Expected double-quoted property name in JSON at position 7 (line 1 column 8)",
  ),
  (
    "{\"a\"",
    "Expected ':' after property name in JSON at position 4 (line 1 column 5)",
  ),
  (
    "{\"a\" 1}",
    "Expected ':' after property name in JSON at position 5 (line 1 column 6)",
  ),
  (
    "{\"a\" \"b\"}",
    "Expected ':' after property name in JSON at position 5 (line 1 column 6)",
  ),
  (
    "{\"a\":1 \"b\"}",
    "Expected ',' or '}' after property value in JSON at position 7 (line 1 column 8)",
  ),
  (
    "[1 2]",
    "Expected ',' or ']' after array element in JSON at position 3 (line 1 column 4)",
  ),
  (
    "[1,2",
    "Expected ',' or ']' after array element in JSON at position 4 (line 1 column 5)",
  ),
  ("[", "Unexpected end of JSON input"),
  ("{\"a\":", "Unexpected end of JSON input"),
  ("[\"a\",", "Unexpected end of JSON input"),
  (
    "\"a\nb\"",
    "Bad control character in string literal in JSON at position 2 (line 1 column 3)",
  ),
  (
    "\"\u{0}\"",
    "Bad control character in string literal in JSON at position 1 (line 1 column 2)",
  ),
  (
    "\"\\x\"",
    "Bad escaped character in JSON at position 2 (line 1 column 3)",
  ),
  ("\"\\", "Unexpected end of JSON input"),
  ("\"abc\\", "Unexpected end of JSON input"),
  (
    "\"\\\"",
    "Unterminated string in JSON at position 3 (line 1 column 4)",
  ),
  (
    "\"abc",
    "Unterminated string in JSON at position 4 (line 1 column 5)",
  ),
  (
    "{\"a",
    "Unterminated string in JSON at position 3 (line 1 column 4)",
  ),
  (
    "\"\\u",
    "Bad Unicode escape in JSON at position 3 (line 1 column 4)",
  ),
  (
    "\"\\u12",
    "Bad Unicode escape in JSON at position 5 (line 1 column 6)",
  ),
  (
    "\"\\u12\"",
    "Bad Unicode escape in JSON at position 5 (line 1 column 6)",
  ),
  (
    "\"\\u12G4\"",
    "Bad Unicode escape in JSON at position 5 (line 1 column 6)",
  ),
  (
    "\"\\ud800\\u12\"",
    "Bad Unicode escape in JSON at position 11 (line 1 column 12)",
  ),
  (
    "1 2",
    "Unexpected non-whitespace character after JSON at position 2 (line 1 column 3)",
  ),
  (
    "{\"a\":1}x",
    "Unexpected non-whitespace character after JSON at position 7 (line 1 column 8)",
  ),
  (
    "\"a\" \"b\"",
    "Unexpected non-whitespace character after JSON at position 4 (line 1 column 5)",
  ),
  (
    "[1]]",
    "Unexpected non-whitespace character after JSON at position 3 (line 1 column 4)",
  ),
  (
    "0x10",
    "Unexpected non-whitespace character after JSON at position 1 (line 1 column 2)",
  ),
  (
    "truex",
    "Unexpected non-whitespace character after JSON at position 4 (line 1 column 5)",
  ),
  (
    "[1,\n\n2 3]",
    "Expected ',' or ']' after array element in JSON at position 7 (line 3 column 3)",
  ),
  (
    "[1,\r\n2 3]",
    "Expected ',' or ']' after array element in JSON at position 7 (line 2 column 3)",
  ),
  (
    "[1,\r\r2 3]",
    "Expected ',' or ']' after array element in JSON at position 7 (line 3 column 3)",
  ),
  (
    "[1,\n\r2 3]",
    "Expected ',' or ']' after array element in JSON at position 7 (line 3 column 3)",
  ),
  (
    "\n\n  \r\n [1 2]",
    "Expected ',' or ']' after array element in JSON at position 10 (line 4 column 5)",
  ),
  (
    "[\n1\n,\r\n\"é😀\u{1}\"]",
    "Bad control character in string literal in JSON at position 11 (line 4 column 5)",
  ),
  (
    "{\"é\":1 2}",
    "Expected ',' or '}' after property value in JSON at position 7 (line 1 column 8)",
  ),
  (
    "\"😀\" x",
    "Unexpected non-whitespace character after JSON at position 5 (line 1 column 6)",
  ),
  ("é", "Unexpected token 'é', \"é\" is not valid JSON"),
  // V8 prints the lone high surrogate '\u{d83d}' where this has U+FFFD.
  (
    "😀",
    "Unexpected token '\u{fffd}', \"😀\" is not valid JSON",
  ),
  (
    "\u{feff}1",
    "Unexpected token '\u{feff}', \"\u{feff}1\" is not valid JSON",
  ),
  (
    "\u{a0}1",
    "Unexpected token '\u{a0}', \"\u{a0}1\" is not valid JSON",
  ),
  (
    "xaaaaaaaaaaaaaaaaaaa",
    "Unexpected token 'x', \"xaaaaaaaaaaaaaaaaaaa\" is not valid JSON",
  ),
  (
    "xaaaaaaaaaaaaaaaaaaaa",
    "Unexpected token 'x', \"xaaaaaaaaa\"... is not valid JSON",
  ),
  (
    "[}1111111111111111111",
    "Unexpected token '}', \"[}111111111\"... is not valid JSON",
  ),
  (
    "[1,1,1,1,},1,1,1,1,1,1,1,1,1,1",
    "Unexpected token '}', \"[1,1,1,1,},1,1,1,1,\"... is not valid JSON",
  ),
  (
    "[1,1,1,1,1,},1,1,1,1,1,1,1,1,1",
    "Unexpected token '}', ...\"1,1,1,1,1,},1,1,1,1,\"... is not valid JSON",
  ),
  (
    "[1,1,1,1,1,1,1,1,1,},1,1,1,1,1",
    "Unexpected token '}', ...\"1,1,1,1,1,},1,1,1,1,\"... is not valid JSON",
  ),
  (
    "[1,1,1,1,1,1,1,1,1,1,},1,1,1,1",
    "Unexpected token '}', ...\"1,1,1,1,1,},1,1,1,1\" is not valid JSON",
  ),
  (
    "[1,1,1,1,1,1,1,1,1,1,1,1,1,1,}",
    "Unexpected token '}', ...\"1,1,1,1,1,}\" is not valid JSON",
  ),
  (
    "[1,1,1,1,\"😀😀😀😀😀\",x]",
    "Unexpected token 'x', ...\"😀😀😀😀\",x]\" is not valid JSON",
  ),
  (
    "[1,1,1,1,1,1,\"éééééééé\",x,1,1,1,1,1,1,1,1,1,1,1]",
    "Unexpected token 'x', ...\"éééééééé\",x,1,1,1,1,\"... is not valid JSON",
  ),
  // V8 ends the snippet with the lone high surrogate '\u{d83d}' where this has U+FFFD.
  (
    "a😀😀😀😀😀😀😀😀😀😀😀",
    "Unexpected token 'a', \"a😀😀😀😀\u{fffd}\"... is not valid JSON",
  ),
  // V8 ends the snippet with the lone high surrogate '\u{d83d}' where this has U+FFFD.
  (
    "[1,\"😀😀😀😀😀😀😀😀\",x,\"😀😀😀😀😀😀😀😀\"]",
    "Unexpected token 'x', ...\"😀😀😀😀\",x,\"😀😀😀\u{fffd}\"... is not valid JSON",
  ),
];

#[test]
fn errors_match_node_v26() {
  for &(input, message) in NODE_V26_ERRORS {
    assert_eq!(
      parse(input).unwrap_err().message,
      message,
      "input {input:?}"
    );
  }
}
