/// Parse the path argument of `/export` or `/import` (TS
/// `getPathCommandArgument`): `None` for no argument; a quoted argument runs
/// to its closing quote; an unquoted one ends at the first whitespace.
pub fn path_command_argument(text: &str, command: &str) -> Option<String> {
  if text == command {
    return None;
  }
  let rest = text.strip_prefix(&format!("{command} "))?;
  let rest = rest.trim_start();
  let first = rest.chars().next()?;
  if first == '"' || first == '\'' {
    let quoted = rest.chars().skip(1).collect::<String>();
    let close = quoted.find(first)?;
    return Some(quoted[..close].to_string());
  }
  if let Some(index) = rest.find(char::is_whitespace) {
    Some(rest[..index].to_string())
  } else {
    Some(rest.to_string())
  }
}

#[cfg(test)]
#[path = "path_argument_tests.rs"]
mod tests;
