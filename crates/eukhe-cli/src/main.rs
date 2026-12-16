// mimalloc returns freed pages to the OS and keeps no per-thread glibc
// arena sprawl, so session-load and attach-snapshot bursts do not stay
// resident (it replaces the glibc mallopt/malloc_trim tuning, which had
// no safe binding).
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() {
    // A closed stdout (`eukhe list | head -1`) must end the run quietly
    // with exit 0, not a panic report (exit 101): every print macro panics
    // on the broken pipe, so the hook recognizes it and exits before any
    // error output. Everything else keeps the default report.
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
    // The in-app terminal pane re-executes this binary as a PTY child
    // helper; it must not start a daemon, session, or any normal CLI
    // state before becoming the interactive command.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(code) = eukhe_tui::tty_pane::run_helper_if_requested(&args) {
        std::process::exit(code);
    }
    // A launcher that asked for a detached session (the daemon spawn)
    // gets it before anything else runs, while the process is still
    // single-threaded; the same holds for its startup stderr pipe.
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
