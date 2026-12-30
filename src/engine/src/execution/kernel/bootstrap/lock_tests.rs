use super::*;

const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

#[test]
fn a_lock_parses_to_its_pins() {
  let text = format!(
            "# header\nPy_YAML==6.0.3 \\\n    --hash=sha256:{A} \\\n    --hash=sha256:{B}\n    # via x\n\
             colorama==0.4.6 ; sys_platform == 'win32' \\\n    --hash=sha256:{A}\n-e .\n    --hash=sha256:{B}\n"
        );
  let pins = parse_lock(&text);
  assert_eq!(
    pins
      .iter()
      .map(|pin| (pin.name.as_str(), pin.version.as_str()))
      .collect::<Vec<_>>(),
    [("py-yaml", "6.0.3"), ("colorama", "0.4.6")]
  );
  assert_eq!(
    pins[0].text,
    format!("Py_YAML==6.0.3 \\\n    --hash=sha256:{A} \\\n    --hash=sha256:{B}")
  );
}

/// A project lock gains the packages Eukhe's lock does not hold and
/// keeps its own; a package of Eukhe's lock is never copied into it.
#[test]
fn a_project_lock_gains_only_what_eukhes_lock_lacks() {
  let runtime = format!("numpy==2.5.4 \\\n    --hash=sha256:{A}\n");
  let project = format!("{PROJECT_LOCK_HEADER}rich==14.0.0 \\\n    --hash=sha256:{A}\n");
  let resolved = format!(
    "numpy==2.5.4 \\\n    --hash=sha256:{A}\nrich==14.0.0 \\\n    --hash=sha256:{A}\n\
             xarray==2026.1.0 \\\n    --hash=sha256:{B}\n"
  );
  let (text, added) = merge_project_lock(&runtime, &project, &resolved);
  assert_eq!(added, ["xarray 2026.1.0"]);
  assert_eq!(
            text,
            format!(
                "{PROJECT_LOCK_HEADER}rich==14.0.0 \\\n    --hash=sha256:{A}\nxarray==2026.1.0 \\\n    --hash=sha256:{B}\n"
            )
        );
  let (again, added) = merge_project_lock(&runtime, &text, &resolved);
  assert_eq!((again, added), (text, Vec::new()));
}

/// Every package the prompt offers is in Eukhe's lock, and the lock
/// pins every requirement to one exact version with a sha256.
#[test]
fn eukhes_lock_holds_every_offered_package_with_hashes() {
  let lock = std::fs::read_to_string(
    Path::new(env!("CARGO_MANIFEST_DIR"))
      .join("../runtime/kernel")
      .join(LOCK_FILE),
  )
  .expect("the checkout's lock");
  let pins = parse_lock(&lock);
  for (distribution, _) in super::super::LOCKED_PACKAGES {
    assert!(
      pins.iter().any(|pin| pin.name == *distribution),
      "{distribution} is offered but not locked"
    );
  }
  assert!(pins.len() >= super::super::LOCKED_PACKAGES.len());
  for pin in &pins {
    assert!(
      pin.text.contains("--hash=sha256:") && !pin.version.is_empty(),
      "{} is not hash-pinned",
      pin.name
    );
  }
}
