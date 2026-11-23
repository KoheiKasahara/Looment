mod scoped_preview;

use std::{
    error::Error,
    io,
    os::windows::ffi::OsStrExt,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};

use scoped_preview::PreviewRoot;
use tauri::{Manager, Url, WebviewUrl, WebviewWindowBuilder, webview::NewWindowResponse};
use webview2_com::{
    CallDevToolsProtocolMethodCompletedHandler, CoreWebView2EnvironmentOptions,
    CreateCoreWebView2EnvironmentCompletedHandler, LaunchingExternalUriSchemeEventHandler,
    Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_RELEASE_CHANNELS_STABLE, CreateCoreWebView2EnvironmentWithOptions,
        ICoreWebView2_18, ICoreWebView2Environment, ICoreWebView2EnvironmentOptions,
        ICoreWebView2EnvironmentOptions3, ICoreWebView2Settings8,
    },
    ProcessFailedEventHandler,
};
use windows::{
    Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
    core::{BOOL, Interface, PCWSTR, w},
};

const APP_URL: &str = "https://tauri.localhost/";
const PASSED: &str = "Momentia check passed";
const FAILED: &str = "Momentia check failed";

struct PreviewState {
    root: PreviewRoot,
    _run: Option<tempfile::TempDir>,
}

#[tauri::command]
fn preview(id: String, state: tauri::State<'_, PreviewState>) -> Result<String, &'static str> {
    state.root.preview(&id).map_err(|_| "Preview unavailable")
}

fn allow_navigation(url: &Url) -> bool {
    matches!(url.as_str(), APP_URL | "https://tauri.localhost/index.html")
}

fn environment(
    profile: &Path,
    browser_flags: String,
) -> Result<ICoreWebView2Environment, Box<dyn Error>> {
    let options = CoreWebView2EnvironmentOptions::default();
    // Configure the options on the GUI thread before handing them to the runtime.
    unsafe {
        options.set_release_channels(COREWEBVIEW2_RELEASE_CHANNELS_STABLE);
        options.set_exclusive_user_data_folder_access(true);
        options.set_additional_browser_arguments(browser_flags);
    }
    let options: ICoreWebView2EnvironmentOptions = options.into();
    let crash_options: ICoreWebView2EnvironmentOptions3 = options.cast()?;
    let mut enabled = BOOL::default();
    unsafe {
        crash_options.SetIsCustomCrashReportingEnabled(true)?;
        crash_options.IsCustomCrashReportingEnabled(&mut enabled)?;
    }
    if !enabled.as_bool() {
        return Err(io::Error::other("Custom WebView2 crash reporting is disabled").into());
    }

    let profile = profile
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect::<Vec<_>>();
    let (send, receive) = mpsc::channel();
    CreateCoreWebView2EnvironmentCompletedHandler::wait_for_async_operation(
        Box::new(move |handler| {
            // The profile and options stay live through the loader call on this STA.
            unsafe {
                CreateCoreWebView2EnvironmentWithOptions(
                    PCWSTR::null(),
                    PCWSTR(profile.as_ptr()),
                    &options,
                    &handler,
                )
            }
            .map_err(webview2_com::Error::WindowsError)
        }),
        Box::new(move |status, environment| {
            send.send(status.map(|()| environment))
                .map_err(|_| windows::core::Error::from(windows::Win32::Foundation::E_FAIL))?;
            Ok(())
        }),
    )?;
    receive
        .recv()??
        .ok_or_else(|| io::Error::other("WebView2 provided no environment").into())
}

fn run() -> Result<(), Box<dyn Error>> {
    let arguments = std::env::args_os().skip(1).collect::<Vec<_>>();
    let offline = arguments
        .iter()
        .any(|argument| argument == "--self-check-offline");
    let crash = arguments
        .iter()
        .any(|argument| argument == "--self-check-crash");
    let observe = arguments.iter().any(|argument| argument == "--observe");
    let self_check =
        offline || crash || arguments.iter().any(|argument| argument == "--self-check");

    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![preview])
        .setup(move |app| {
            let run = tempfile::Builder::new()
                .prefix("momentia-webview-poc-")
                .tempdir()?;
            let root = PreviewRoot::create(&run.path().join("media"))?;
            let profile = run.path().join("profile");
            let mut flags = Vec::new();
            if offline {
                flags.push(
                    "--host-resolver-rules=\"MAP * ~NOTFOUND, EXCLUDE *.localhost\"".to_owned(),
                );
                flags.push("--proxy-server=127.0.0.1:9".to_owned());
            }
            if observe {
                let net_log = run.path().join("netlog.json");
                flags.push(format!("--log-net-log=\"{}\"", net_log.display()));
                // Trace location is local-only and only printed for an explicit observation run.
                eprintln!("Observation directory: {}", run.path().display());
            }

            let environment = environment(&profile, flags.join(" "))?;
            let environment_address = environment.as_raw() as usize;
            let policy_ready = Arc::new(AtomicBool::new(false));
            let navigation_policy_ready = policy_ready.clone();
            let run = if observe {
                let _ = run.keep();
                None
            } else {
                Some(run)
            };
            app.manage(PreviewState { root, _run: run });

            let mut builder = WebviewWindowBuilder::new(
                app,
                "preview",
                WebviewUrl::External(Url::parse("about:blank")?),
            )
            .title("Momentia WebView2 PoC")
            .inner_size(480.0, 400.0)
            .visible(false)
            .devtools(false)
            .disable_drag_drop_handler()
            .use_https_scheme(true)
            .data_directory(profile)
            .with_environment(environment)
            .on_navigation(move |url| {
                if navigation_policy_ready.load(Ordering::Relaxed) {
                    allow_navigation(url)
                } else {
                    url.as_str() == "about:blank"
                }
            })
            .on_new_window(|_, _| NewWindowResponse::Deny);
            if self_check {
                builder = builder
                    .initialization_script("window.__MOMENTIA_SELF_CHECK__ = true;")
                    .on_document_title_changed(move |window, title| {
                        if title != PASSED && title != FAILED {
                            return;
                        }
                        if window.set_title(&title).is_err() {
                            window.app_handle().exit(1);
                        }
                        if crash && title == PASSED {
                            let app = window.app_handle().clone();
                            if window
                                .with_webview(move |view| {
                                    // Explicit synthetic trial: crash this renderer without changing host settings.
                                    let result = unsafe {
                                        view.controller().CoreWebView2().and_then(|webview| {
                                            let handler =
                                                CallDevToolsProtocolMethodCompletedHandler::create(
                                                    Box::new(|_, _| Ok(())),
                                                );
                                            webview.CallDevToolsProtocolMethod(
                                                w!("Page.crash"),
                                                w!("{}"),
                                                &handler,
                                            )
                                        })
                                    };
                                    if result.is_err() {
                                        eprintln!("Renderer crash request failed");
                                        app.exit(1);
                                    }
                                })
                                .is_err()
                            {
                                window.app_handle().exit(1);
                            }
                        }
                    });
            }
            let window = builder.build()?;
            let configured_window = window.clone();
            window.with_webview(move |view| {
                let configure = || -> Result<(), Box<dyn Error>> {
                    // This runs on the owning STA before packaged content is navigated or shown.
                    if view.environment().as_raw() as usize != environment_address {
                        return Err(io::Error::other("The WebView2 environment changed").into());
                    }
                    let webview = unsafe { view.controller().CoreWebView2()? };
                    let settings: ICoreWebView2Settings8 = unsafe { webview.Settings()? }.cast()?;
                    let mut reputation_checks = BOOL::default();
                    unsafe {
                        settings.SetIsReputationCheckingRequired(false)?;
                        settings.IsReputationCheckingRequired(&mut reputation_checks)?;
                    }
                    if reputation_checks.as_bool() {
                        return Err(io::Error::other("WebView2 SmartScreen is enabled").into());
                    }
                    let external_uri: ICoreWebView2_18 = webview.cast()?;
                    let block_external =
                        LaunchingExternalUriSchemeEventHandler::create(Box::new(|_, args| {
                            if let Some(args) = args {
                                unsafe { args.SetCancel(true)? };
                            }
                            Ok(())
                        }));
                    unsafe {
                        external_uri.add_LaunchingExternalUriScheme(&block_external, &mut 0)?
                    };
                    if observe || crash {
                        let handler = ProcessFailedEventHandler::create(Box::new(|_, event| {
                            if let Some(event) = event {
                                let mut kind = Default::default();
                                unsafe { event.ProcessFailedKind(&mut kind)? };
                                eprintln!("WebView2 process failure kind={}", kind.0);
                            }
                            Ok(())
                        }));
                        unsafe { webview.add_ProcessFailed(&handler, &mut 0)? };
                    }
                    // Tauri's protocol is served locally by Wry instead of a listening server.
                    policy_ready.store(true, Ordering::Relaxed);
                    unsafe { webview.Navigate(w!("https://tauri.localhost/"))? };
                    configured_window.show()?;
                    Ok(())
                };
                if configure().is_err() {
                    eprintln!("Could not apply the local WebView2 policy");
                    configured_window.app_handle().exit(1);
                }
            })?;
            Ok(())
        })
        .run(tauri::generate_context!())?;
    Ok(())
}

fn main() -> std::process::ExitCode {
    // The custom environment is created before Tauri builds its first window.
    if unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_err() {
        eprintln!("Could not initialize the WebView2 COM apartment");
        return std::process::ExitCode::FAILURE;
    }
    let result = run();
    unsafe { CoUninitialize() };
    match result {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(_) => {
            eprintln!("Momentia WebView2 PoC could not start");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_only_packaged_top_level_routes() {
        for allowed in [APP_URL, "https://tauri.localhost/index.html"] {
            assert!(allow_navigation(&Url::parse(allowed).unwrap()));
        }
        for denied in [
            "https://invalid.invalid/",
            "https://tauri.localhost.invalid/",
            "https://tauri.localhost:8443/",
            "https://user@tauri.localhost/",
            "http://tauri.localhost/",
            "https://tauri.localhost/subpage",
            "https://tauri.localhost/?next=external",
            "file:///C:/outside.png",
            "data:text/plain,synthetic",
        ] {
            assert!(
                !allow_navigation(&Url::parse(denied).unwrap()),
                "accepted {denied}"
            );
        }
    }
}
