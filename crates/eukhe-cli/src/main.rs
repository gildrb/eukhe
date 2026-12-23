#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() {
  let default_hook = std::panic::take_hook();
  std::panic::set_hook(Box::new(move |info| {
    // A panic payload is a String or a &str: read its text once, from
    // whichever shape it arrived in, and ask the question once.
    let broken_pipe = info
      .payload()
      .downcast_ref::<String>()
      .map(String::as_str)
      .or_else(|| info.payload().downcast_ref::<&str>().copied())
      .is_some_and(|message| message.contains("Broken pipe"));
    if broken_pipe {
      std::process::exit(0);
    }
    default_hook(info);
  }));
  let args: Vec<String> = std::env::args().skip(1).collect();
  if let Some(code) = eukhe_tui::tty_pane::run_helper_if_requested(&args) {
    std::process::exit(code);
  }
  if let Err(error) = eukhe_core::platform::process::enter_requested_session() {
    eprintln!("Error: starting a new session failed: {error}");
    std::process::exit(1);
  }
  eukhe_core::platform::process::claim_startup_stderr();
  // The allocator options a daemon launch set end with this process: its
  // own children do not inherit them.
  eukhe_daemon::platform::take_allocator_options();
  // The cvar table is checked here, before any session runs: a table that
  // declares an id twice or a default of the wrong type stops eukhe now.
  let _ = eukhe_core::settings::cvar::registry();
  let code = eukhe_cli::main_with_runtime(&args, &eukhe_cli::PrintRuntime);
  std::process::exit(code);
}
