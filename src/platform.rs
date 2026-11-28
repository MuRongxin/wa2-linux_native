//! Runtime tools for the desktop engine. A Windows bundle is self-contained:
//! decoder processes are started by absolute path, without console windows.
use std::process::Command;

pub fn tool(name: &str) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let exe = std::env::current_exe().expect("cannot locate the game executable");
        let mut cmd = Command::new(exe.with_file_name(format!("{name}.exe")));
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        cmd
    }
    #[cfg(not(windows))]
    Command::new(name)
}
