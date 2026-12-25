use super::*;
use crate::ax::fake::props;

#[allow(
  clippy::trivially_copy_pass_by_ref,
  reason = "the registry passes handles by reference"
)]
fn alive(_: &u64) -> Liveness {
  Liveness::Alive
}

/// One observation of `window` reading `elements` (handle, role, title).
fn observe(
  registry: &mut Registry<u64>,
  window: &WindowId,
  elements: &[(u64, Role, &str)],
) -> Vec<ElementRef> {
  let generation = registry.begin_read(window, ReadKind::Snapshot);
  let refs = elements
    .iter()
    .map(|(handle, role, title)| {
      registry.register(
        alive,
        window,
        generation,
        *handle,
        &props(role.clone(), title),
        Uniqueness::Unknown,
      )
    })
    .collect();
  registry.end_snapshot(window, generation);
  refs
}

fn expired(reference: ElementRef) -> Result<(), StaleRef> {
  Err(StaleRef {
    reference,
    cause: StaleCause::Expired,
  })
}

fn resolves(registry: &Registry<u64>, reference: ElementRef) -> Result<(), StaleRef> {
  registry.resolve(reference).map(|_| ())
}

#[test]
fn a_ref_survives_one_missed_observation_and_expires_after_two() {
  let window = WindowId::new("1");
  let mut registry = Registry::default();
  let [save, quit] = observe(
    &mut registry,
    &window,
    &[(1, Role::Button, "Save"), (2, Role::Button, "Quit")],
  )[..] else {
    panic!("two refs");
  };
  assert_eq!(
    observe(&mut registry, &window, &[(1, Role::Button, "Save")]),
    [save]
  );
  assert_eq!(resolves(&registry, quit), Ok(()));
  observe(&mut registry, &window, &[(1, Role::Button, "Save")]);
  assert_eq!(resolves(&registry, save), Ok(()));
  assert_eq!(resolves(&registry, quit), expired(quit));
}

#[test]
fn a_new_role_or_label_mints_a_new_ref_and_the_old_one_expires() {
  let window = WindowId::new("1");
  let mut registry = Registry::default();
  let first = observe(&mut registry, &window, &[(1, Role::TextField, "City")]);
  let second = observe(&mut registry, &window, &[(1, Role::TextField, "Street")]);
  assert_ne!(first, second);
  assert_eq!(resolves(&registry, first[0]), Ok(()));
  let third = observe(&mut registry, &window, &[(1, Role::TextField, "Street")]);
  assert_eq!(third, second);
  assert_eq!(resolves(&registry, first[0]), expired(first[0]));
}

#[test]
fn a_gone_element_is_never_renewed_onto_its_successor() {
  let window = WindowId::new("1");
  let mut registry = Registry::default();
  let first = observe(&mut registry, &window, &[(7, Role::Button, "OK")]);
  let generation = registry.begin_read(&window, ReadKind::Snapshot);
  let again = registry.register(
    |_| Liveness::Gone,
    &window,
    generation,
    7,
    &props(Role::Button, "OK"),
    Uniqueness::Unknown,
  );
  assert_ne!(again, first[0]);
}

#[test]
fn refs_are_kept_per_window() {
  let (one, two) = (WindowId::new("1"), WindowId::new("2"));
  let mut registry = Registry::default();
  let a = observe(&mut registry, &one, &[(1, Role::Button, "OK")]);
  observe(&mut registry, &two, &[(2, Role::Button, "OK")]);
  observe(&mut registry, &two, &[(2, Role::Button, "OK")]);
  assert_eq!(resolves(&registry, a[0]), Ok(()));
  assert_eq!(
    registry
      .resolve(a[0])
      .map(|(handle, window)| (*handle, window.clone())),
    Ok((1, one))
  );
}
