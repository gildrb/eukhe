use eukhe_core::execution::kernel::{
  ensure_kernel_python, kernel_state, lock_project_packages, pinned_python_version,
  unused_kernel_venv, EnsureKernelPythonOptions, KernelFetchState,
};

use crate::config::APP_NAME;
use crate::public_command::{async_runtime, finish, usage_failure};

pub fn run_kernel_command(args: &[String]) -> i32 {
  match args {
    [command] if command == "install" => install(),
    [command, check_flag] if command == "install" && check_flag == "--check" => check(),
    [command, requirements @ ..]
      if command == "lock"
        && !requirements.is_empty()
        && requirements.iter().all(|arg| !arg.starts_with('-')) =>
    {
      lock(requirements)
    }
    _ => usage_failure(
      "kernel",
      format_args!(
        "Usage: {APP_NAME} kernel install [--check] | {APP_NAME} kernel lock <requirement>..."
      ),
    ),
  }
}

fn progress() -> EnsureKernelPythonOptions {
  EnsureKernelPythonOptions {
    python_skills: Vec::new(),
    on_progress: Some(std::sync::Arc::new(|message: &str| println!("{message}"))),
  }
}

fn check() -> i32 {
  let cwd = std::env::current_dir().ok();
  match kernel_state(cwd.as_deref()) {
    Ok(KernelFetchState::Ready(kernel)) => {
      println!("ready: {}", kernel.describe());
      0
    }
    Ok(KernelFetchState::NotFetched) => {
      println!(
                "not fetched: Python {} is fetched at the first kernel start, or now with `{APP_NAME} kernel install`",
                pinned_python_version()
            );
      1
    }
    Err(error) => crate::public_command::fail(error),
  }
}

fn install() -> i32 {
  let Some(runtime) = async_runtime() else {
    return 1;
  };
  let cwd = std::env::current_dir().ok();
  finish(
    runtime
      .block_on(ensure_kernel_python(progress(), cwd.as_deref()))
      .map(|kernel| {
        if let Some(old) = unused_kernel_venv() {
          println!(
            "unused: {} (the kernel env of earlier versions) can be deleted",
            old.display()
          );
        }
        println!("ready: {}", kernel.describe());
      }),
  )
}

fn lock(requirements: &[String]) -> i32 {
  let Some(runtime) = async_runtime() else {
    return 1;
  };
  let cwd = match std::env::current_dir() {
    Ok(cwd) => cwd,
    Err(error) => {
      eprintln!("Error: cannot read the current directory: {error}");
      return 1;
    }
  };
  let report = |message: &str| println!("{message}");
  finish(
    runtime
      .block_on(lock_project_packages(&cwd, requirements, &report))
      .map(|change| {
        if change.added.is_empty() {
          println!(
            "already locked: nothing to add to {}",
            change.lock.display()
          );
        } else {
          for package in &change.added {
            println!("locked: {package}");
          }
          println!("wrote {}", change.lock.display());
        }
      }),
  )
}
