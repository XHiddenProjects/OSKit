//! Starts helper programs without letting Windows open (and flash) a console window.
use std::ffi::OsStr;
use std::process::Command;

/// Like `Command::new`, but on Windows the program runs with no console window.
pub fn command(program: impl AsRef<OsStr>) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}
