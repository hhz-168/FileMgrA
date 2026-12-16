//! Headless search daemon entry point.
//!
//! Built as a GUI-subsystem binary so launching it through UAC never flashes a
//! console window. There is no GUI and no installation; it is started on
//! demand and stays resident to serve the named pipe.

#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() {
    #[cfg(windows)]
    {
        let pipe = filemgr_searchd::protocol::DEFAULT_PIPE_NAME;
        if let Err(err) = filemgr_searchd::daemon::run_daemon(pipe) {
            filemgr_searchd::daemon::log(&format!("daemon failed to start: {err}"));
        }
    }
}
