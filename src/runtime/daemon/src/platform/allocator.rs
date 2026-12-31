struct LaunchDefault {
  name: &'static str,
  value: &'static str,
  marker: &'static str,
  overrides: &'static [&'static str],
}

const LAUNCH_DEFAULTS: &[LaunchDefault] = &[
  LaunchDefault {
    name: "MIMALLOC_PURGE_DELAY",
    value: "250",
    marker: "EUKHE_ALLOCATOR_OPTIONS_SET",
    overrides: &[],
  },
  #[cfg(target_os = "linux")]
  LaunchDefault {
    name: "MIMALLOC_ARENA_EAGER_COMMIT",
    value: "0",
    marker: "EUKHE_ALLOCATOR_ARENA_SET",
    overrides: &[
      "MIMALLOC_EAGER_REGION_COMMIT",
      "MIMALLOC_ALLOW_LARGE_OS_PAGES",
    ],
  },
];

pub fn set_allocator_options(command: &mut std::process::Command) {
  for option in LAUNCH_DEFAULTS {
    if std::env::var_os(option.name).is_none()
      && !option
        .overrides
        .iter()
        .any(|key| std::env::var_os(key).is_some())
    {
      command
        .env(option.name, option.value)
        .env(option.marker, "1");
    }
  }
}

pub fn take_allocator_options() {
  for option in LAUNCH_DEFAULTS {
    if std::env::var_os(option.marker).is_some() {
      std::env::remove_var(option.name);
      std::env::remove_var(option.marker);
    }
  }
}
