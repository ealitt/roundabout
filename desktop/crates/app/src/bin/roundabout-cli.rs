use std::io::Write;

fn main() {
    let ok = roundabout::cli::run_all();
    let _ = std::io::stdout().flush();
    leave(if ok { 0 } else { 1 })
}

/// Ends at once. A graphics card may still be getting SAM ready in the background, and an
/// ordinary exit would wait for it, or trip over it.
#[cfg(unix)]
fn leave(code: i32) -> ! {
    unsafe extern "C" {
        fn _exit(code: i32) -> !;
    }
    unsafe { _exit(code) }
}
#[cfg(not(unix))]
fn leave(code: i32) -> ! {
    std::process::exit(code)
}
