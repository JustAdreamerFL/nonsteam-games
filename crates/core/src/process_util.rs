//! Small cross-platform process helpers.

/// Mark a command as a hidden helper on Windows. The app, launcher and
/// updater are GUI-subsystem processes with no console of their own, so a
/// console-subsystem child such as `tasklist` would otherwise get a fresh
/// console window that flashes on screen while it runs.
pub fn hide_console(command: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    {
        let _ = command;
    }
}
