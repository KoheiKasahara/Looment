#![cfg_attr(not(debug_assertions), windows_subsystem = "console")]

fn main() -> std::process::ExitCode {
    std::panic::set_hook(Box::new(|_| {}));
    match momentia_catalog::worker_stdio() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(_) => std::process::ExitCode::FAILURE,
    }
}
