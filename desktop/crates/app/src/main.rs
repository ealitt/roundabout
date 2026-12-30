// No console window beside the app on Windows. The command line has its own program.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Files opened with the app go straight in; anything else that has words is for the
    // command line.
    if args.first().is_some_and(|a| ["build", "mcp", "list", "help", "--help", "--version", "cards"].contains(&a.as_str())) {
        return roundabout::cli::main();
    }
    roundabout::ui::open(args.into_iter().map(Into::into).collect())
}
