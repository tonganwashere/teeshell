use std::ffi::c_int;
use std::path::PathBuf;

use nix::sys::signal::{SaFlags, SigAction, SigHandler, SigSet, Signal, sigaction};

extern "C" fn handle_sigint(_: c_int) {}

pub fn setup_signals() {
    let action = SigAction::new(
        SigHandler::Handler(handle_sigint),
        SaFlags::empty(),
        SigSet::empty(),
    );

    // caught handler resets to SIG_DFL in children on exec
    unsafe {
        let _ = sigaction(Signal::SIGINT, &action);
    }
}

pub fn normalize_path(path: PathBuf) -> PathBuf {
    path
}

pub fn path_list_separator() -> &'static str {
    ":"
}

pub fn is_path_var(name: &str) -> bool {
    name == "PATH"
}
