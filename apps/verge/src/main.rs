#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() {
    // Explorer must not create a console for the GUI. A CLI invocation can
    // still write to its caller's console or inherited pipes.
    #[cfg(windows)]
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("cli")) {
        use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
        // SAFETY: the constant selects our parent and takes no borrowed handles.
        // Redirected invocations can have valid pipes without a parent console.
        unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
    }
    verge::run();
}
