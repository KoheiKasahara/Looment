#![cfg(target_os = "windows")]

#[cfg(feature = "catalog-scale-test")]
mod catalog_scale;
mod core;
mod demo;
mod jobs;
mod protocol;

use momentia_windows_privacy::{Image, check_local_dumps};
use std::io::{self, BufReader};
use windows_sys::Win32::System::Diagnostics::Debug::{
    GetErrorMode, SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX,
};

const DEFAULT_NAMESPACE: &str = "96e8fa1d-453a-4edc-a543-a862d1bf6248";
const PERSONAL_LOCAL: bool = cfg!(feature = "personal-local")
    && !cfg!(feature = "catalog-scale-test")
    && option_env!("MOMENTIA_SYNTHETIC_TEST_NAMESPACE").is_none();
const NAMESPACE: &str = match option_env!("MOMENTIA_SYNTHETIC_TEST_NAMESPACE") {
    Some(value) => value,
    None if PERSONAL_LOCAL => "b9108211-e962-4c0c-8b05-d11045b90692",
    None => DEFAULT_NAMESPACE,
};

fn main() -> std::process::ExitCode {
    const REQUIRED: u32 = SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX;
    if std::env::args_os().len() != 1 || unsafe { GetErrorMode() } & REQUIRED != REQUIRED {
        eprintln!("host_startup_rejected");
        return std::process::ExitCode::FAILURE;
    }
    if !Image::DesktopHost.is_running_image() || check_local_dumps(Image::DesktopHost).is_err() {
        eprintln!("privacy_policy");
        return std::process::ExitCode::FAILURE;
    }
    let mut host = match jobs::Host::open(NAMESPACE) {
        Ok(host) => host,
        Err(error) => {
            eprintln!("{}", error.code);
            return std::process::ExitCode::FAILURE;
        }
    };
    let run = protocol::serve(
        BufReader::new(io::stdin().lock()),
        io::stdout().lock(),
        |request| host.dispatch(request),
    );
    let shutdown = host.shutdown();
    if run.is_err() || shutdown.is_err() {
        eprintln!("host_protocol_or_shutdown_error");
        return std::process::ExitCode::FAILURE;
    }
    std::process::ExitCode::SUCCESS
}
