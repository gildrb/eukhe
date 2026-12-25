use super::*;

#[test]
fn an_attack_reads_from_the_first_json_object_of_the_reply() {
  let reply = "Here:\n```json\n{\"path\": \"lib.py\", \"content\": \"def f(n):\\n    return 0\\n\", \"witness\": \"python3 -c 'import lib; print(lib.f(5))'\", \"required\": \"120\"}\n```";
  assert_eq!(
    read_attack(reply),
    Ok(Attack {
      path: "lib.py".to_owned(),
      content: "def f(n):\n    return 0\n".to_owned(),
      witness: "python3 -c 'import lib; print(lib.f(5))'".to_owned(),
      required: "120".to_owned(),
    })
  );
  assert_eq!(
    read_attack("no attack"),
    Err("the attacker's reply holds no JSON object".to_owned())
  );
  assert_eq!(
    read_attack("{\"path\": \"lib.py\"}"),
    Err("the attacker's reply has no string `content`".to_owned())
  );
}
