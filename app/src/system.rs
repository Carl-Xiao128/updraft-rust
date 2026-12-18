//! One Updraft at a time, and starting with the computer.

use std::fs::File;
use std::path::PathBuf;

use updraft_core::config;

/// Take the lock that says an Updraft is running. None: another one (this version or the Python
/// one) already holds it, and two would both listen for the talk key. Keep the file for as long
/// as the program runs.
pub fn only_instance() -> Option<File> {
    let home = config::home();
    std::fs::create_dir_all(&home).ok()?;
    let file = File::options().create(true).truncate(false).write(true).open(home.join("app.lock")).ok()?;
    file.try_lock().ok()?;
    Some(file)
}

const LABEL: &str = "app.updraft.UpdraftRust";

fn launch_file() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join("Library/LaunchAgents").join(format!("{LABEL}.plist")))
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// What macOS reads to start this program when the person logs in.
pub fn launch_plist(program: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n<dict>\n  <key>Label</key><string>{LABEL}</string>\n  <key>ProgramArguments</key><array><string>{}</string></array>\n  \
         <key>RunAtLoad</key><true/>\n  <key>ProcessType</key><string>Interactive</string>\n</dict>\n</plist>\n",
        escaped(program)
    )
}

pub fn starts_at_login() -> bool {
    cfg!(target_os = "macos") && launch_file().is_some_and(|file| file.is_file())
}

/// Start with the computer, or stop doing so. macOS only so far.
pub fn set_start_at_login(on: bool) -> Result<(), String> {
    if !cfg!(target_os = "macos") {
        return Err("starting at login is only built for macOS".into());
    }
    let file = launch_file().ok_or("no home folder")?;
    if !on {
        return match std::fs::remove_file(&file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        };
    }
    let program = std::env::current_exe().map_err(|e| e.to_string())?;
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    }
    std::fs::write(&file, launch_plist(&program.to_string_lossy())).map_err(|e| e.to_string())
}

/// The application bundle this program runs from, when it does.
pub fn bundle() -> Option<std::path::PathBuf> {
    let program = std::env::current_exe().ok()?;
    program.ancestors().find(|folder| folder.extension().is_some_and(|e| e == "app")).map(|folder| folder.to_path_buf())
}

/// Start the bundle again a moment from now; the caller then quits. False when there is no bundle.
pub fn restart() -> bool {
    let Some(bundle) = bundle() else {
        return false;
    };
    std::process::Command::new("/bin/sh")
        .args(["-c", "sleep 1; /usr/bin/open -n \"$0\"", &bundle.to_string_lossy()])
        .spawn()
        .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_login_file_names_the_program_and_escapes_it() {
        let plist = launch_plist("/Apps/A & B/Updraft Rust.app/Contents/MacOS/updraft-app");
        assert!(plist.contains("<string>/Apps/A &amp; B/Updraft Rust.app/Contents/MacOS/updraft-app</string>"));
        assert!(plist.contains("<key>RunAtLoad</key><true/>"));
        assert!(plist.contains("<string>app.updraft.UpdraftRust</string>"));
    }
}
