#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() {
  let default_hook = std::panic::take_hook();
  std::panic::set_hook(Box::new(move |info| {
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
  if let Err(error) = eukhe_platform::subprocess::enter_requested_session() {
    eprintln!("Error: starting a new session failed: {error}");
    std::process::exit(1);
  }
  eukhe_platform::subprocess::claim_startup_stderr();
  eukhe_daemon::platform::take_allocator_options();
  let _ = eukhe_core::resources::settings::cvar::registry();
  let code = eukhe_cli::main_with_runtime(&args, &eukhe_cli::PrintRuntime);
  std::process::exit(code);
}
