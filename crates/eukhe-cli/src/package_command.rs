//! Package command validation and help, ported from
//! `package-manager-cli.ts` (`handlePackageCommand`, `parsePackageCommand`,
//! `printPackageCommandHelp`).

use eukhe_core::packages::{PackageManager, ProgressEvent, ProgressEventKind, UserOrProject};

use crate::config::{get_agent_dir, APP_NAME, CONFIG_DIR_NAME};

/// Result of running a package command: printed output is handled here, and the
/// exit code is reported for the caller to propagate.
#[derive(Debug, Clone)]
pub struct PackageCommandOutcome {
    pub exit_code: Option<i32>,
}

const HANDLED_OK: PackageCommandOutcome = PackageCommandOutcome { exit_code: None };

fn fail(message: &str, hint: Option<&str>) -> PackageCommandOutcome {
    eprintln!("Error: {message}");
    if let Some(hint) = hint {
        eprintln!("{hint}");
    }
    PackageCommandOutcome { exit_code: Some(1) }
}

/// A usage failure (unknown option, unexpected argument, missing source):
/// exit `2`.
fn fail_usage(message: &str, hint: Option<&str>) -> PackageCommandOutcome {
    let mut outcome = fail(message, hint);
    outcome.exit_code = Some(2);
    outcome
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PackageCommand {
    Install,
    Remove,
    Update,
    List,
}

fn print_package_command_help(command: PackageCommand, usage: std::fmt::Arguments<'_>) {
    match command {
        PackageCommand::Install => println!(
            "Usage:\n  {usage}\n\nInstall a package and add it to settings.\n\nOptions:\n  --local    Install project-locally ({CONFIG_DIR_NAME}/settings.json)\n\nExamples:\n  {APP_NAME} package install npm:@foo/bar\n  {APP_NAME} package install git:github.com/user/repo\n  {APP_NAME} package install git:git@github.com:user/repo\n  {APP_NAME} package install https://github.com/user/repo\n  {APP_NAME} package install ssh://git@github.com/user/repo\n  {APP_NAME} package install ./local/path\n"
        ),
        PackageCommand::Remove => println!(
            "Usage:\n  {usage}\n\nRemove a package and its source from settings.\n\nOptions:\n  --local    Remove from project settings ({CONFIG_DIR_NAME}/settings.json)\n\nExamples:\n  {APP_NAME} package remove npm:@foo/bar\n"
        ),
        PackageCommand::Update => println!(
            "Usage:\n  {usage}\n\nUpdate installed packages.\n\nCommands:\n  {APP_NAME} package update           Update installed packages\n  {APP_NAME} package update <source>  Update one package\n"
        ),
        PackageCommand::List => println!(
            "Usage:\n  {usage}\n\nList installed packages from user and project settings.\n"
        ),
    }
}

/// Run a package command, mirroring `handlePackageCommand`: validation and
/// help here, the package manager subsystem below.
pub fn handle_package_command(args: &[String]) -> PackageCommandOutcome {
    let (command, command_name, operands) = match args.first().map(String::as_str) {
        Some("install") => (PackageCommand::Install, "install", " <source> [--local]"),
        Some("remove" | "uninstall") => (PackageCommand::Remove, "remove", " <source> [--local]"),
        Some("update") => (PackageCommand::Update, "update", " [source]"),
        Some("list") => (PackageCommand::List, "list", ""),
        _ => return HANDLED_OK,
    };
    let usage = format_args!("{APP_NAME} package {command_name}{operands}");
    let accepts_local = matches!(command, PackageCommand::Install | PackageCommand::Remove);
    let mut scope = UserOrProject::User;
    let mut source = None;
    let mut invalid_option = None;
    let mut invalid_argument = None;
    for arg in &args[1..] {
        match arg.as_str() {
            "-h" | "--help" => {
                print_package_command_help(command, usage);
                return HANDLED_OK;
            }
            "--local" if accepts_local => scope = UserOrProject::Project,
            option if option.starts_with('-') => {
                invalid_option.get_or_insert(option);
            }
            value if source.is_none() => source = Some(value),
            extra => {
                invalid_argument.get_or_insert(extra);
            }
        }
    }

    if let Some(invalid_option) = invalid_option {
        if invalid_option == "-l" && accepts_local {
            return fail_usage("Option -l was removed. Use \"--local\".", None);
        }
        return fail_usage(
            &format!("Unknown option {invalid_option} for \"{command_name}\"."),
            Some(&format!("Use \"{APP_NAME} --help\" or \"{usage}\".")),
        );
    }
    if let Some(invalid_argument) = invalid_argument {
        return fail_usage(
            &format!("Unexpected argument {invalid_argument}."),
            Some(&format!("Usage: {usage}")),
        );
    }

    match (command, source) {
        (PackageCommand::Install | PackageCommand::Remove, None) => fail_usage(
            &format!("Missing {command_name} source."),
            Some(&format!("Usage: {usage}")),
        ),
        (PackageCommand::Install, Some(source)) => {
            match package_manager().install_and_persist(source, scope) {
                Ok(()) => {
                    println!("Installed {source}");
                    HANDLED_OK
                }
                Err(error) => fail(&error.to_string(), None),
            }
        }
        (PackageCommand::Remove, Some(source)) => {
            match package_manager().remove_and_persist(source, scope) {
                Ok(true) => {
                    println!("Removed {source}");
                    HANDLED_OK
                }
                Ok(false) => fail(
                    &format!(
                        "Couldn't find package {source} in the {} settings.",
                        scope.as_str()
                    ),
                    Some(&format!(
                        "See what is installed:\n    {APP_NAME} package list"
                    )),
                ),
                Err(error) => fail(&error.to_string(), None),
            }
        }
        (PackageCommand::List, _) => {
            print_package_list(&package_manager().list_configured_packages());
            HANDLED_OK
        }
        (PackageCommand::Update, source) => match package_manager().update(source) {
            Ok(()) => {
                println!("Updated {}", source.unwrap_or("packages"));
                HANDLED_OK
            }
            Err(error) => fail(&error.to_string(), None),
        },
    }
}

fn package_manager() -> PackageManager {
    let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
    let agent_dir = get_agent_dir();
    let mut settings = eukhe_core::settings::SettingsManager::create(&cwd, &agent_dir);
    report_settings_errors(&mut settings, "package command");

    let mut manager = PackageManager::new(cwd, agent_dir, settings);
    manager.set_progress_callback(Box::new(|event: &ProgressEvent| {
        if event.kind == ProgressEventKind::Start {
            // Progress belongs on stderr; stdout is the result's stream.
            if let Some(message) = &event.message {
                eprintln!("{message}");
            }
        }
    }));
    manager
}

/// Print the configured package list (user section, then project section).
fn print_package_list(packages: &[eukhe_core::packages::ConfiguredPackage]) {
    if packages.is_empty() {
        println!("No packages installed.");
        return;
    }
    // A blank line precedes every section after the first printed one.
    let mut printed = false;
    for (heading, scope) in [
        ("User packages:", UserOrProject::User),
        ("Project packages:", UserOrProject::Project),
    ] {
        let mut section = packages
            .iter()
            .filter(|package| package.scope == scope)
            .peekable();
        if section.peek().is_none() {
            continue;
        }
        if printed {
            println!();
        }
        printed = true;
        println!("{heading}");
        for package in section {
            print_configured_package(package);
        }
    }
}

fn print_configured_package(package: &eukhe_core::packages::ConfiguredPackage) {
    let suffix = if package.filtered { " (filtered)" } else { "" };
    println!("  {}{suffix}", package.source);
    if let Some(installed_path) = &package.installed_path {
        println!("    {}", installed_path.display());
    }
}

/// Print settings-load warnings exactly once (`Warning (<context>, <scope>
/// settings): <message>`).
pub(crate) fn report_settings_errors(
    settings: &mut eukhe_core::settings::SettingsManager,
    context: &str,
) {
    for error in settings.drain_errors() {
        let scope = match error.scope {
            eukhe_core::settings::SettingsScope::Global => "global",
            eukhe_core::settings::SettingsScope::Project => "project",
        };
        eprintln!("Warning ({context}, {scope} settings): {}", error.message);
    }
}
