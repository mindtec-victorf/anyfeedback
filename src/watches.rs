//! Ending the `watch` processes of a Windows command that is about to be replaced by the installer.

use std::path::Path;

/// First version whose `watch` moves to the updated server by itself.
const FOLLOWS_UPDATES: &str = "2.9.3";

/// Return whether the command line `line` runs the `watch` verb of an `anyfeedback` program, quoted or not.
#[cfg(any(windows, test))]
fn is_watch(line: &str) -> bool {
    regex::Regex::new(r"(?i)anyfeedback(\.exe)?\W*\s+watch(\s|$)").is_ok_and(|r| r.is_match(line))
}

/// Return whether `said`, the output of `anyfeedback --version`, names a version below `FOLLOWS_UPDATES`. An output without a
/// version is not old.
fn is_old(said: &str) -> bool {
    said.split_whitespace().last().filter(|v| v.starts_with(|c: char| c.is_ascii_digit())).is_some_and(|v| crate::server::is_newer(FOLLOWS_UPDATES, v))
}

/// End every `watch` process of the command the Windows installer put in `.anyfeedback\bin` of the person's profile, when that
/// command is older than `FOLLOWS_UPDATES`, and return how many ended. Does nothing when it is missing, does not tell its
/// version or is recent, and outside Windows. Processes of other programs, and those running another verb, are left alone.
pub fn end_old() -> usize {
    if !cfg!(windows) { return 0; }
    let Some(profile) = std::env::var_os("USERPROFILE") else { return 0 };
    let exe = Path::new(&profile).join(".anyfeedback").join("bin").join("anyfeedback.exe");
    let said = std::process::Command::new(&exe).arg("--version").output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    if is_old(&said) { end(&exe) } else { 0 }
}

/// End every `watch` process that runs the program `exe` and return how many ended. Always 0 outside Windows.
#[cfg(not(windows))]
fn end(_exe: &Path) -> usize { 0 }

/// End every `watch` process that runs the program `exe` and return how many ended. Always 0 outside Windows.
#[cfg(windows)]
fn end(exe: &Path) -> usize {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
    use windows_sys::Win32::System::Threading::*;
    let Ok(exe) = std::fs::canonicalize(exe) else { return 0 };
    let mut ended = 0;
    unsafe {
        let all = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if all == INVALID_HANDLE_VALUE { return 0; }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(all, &mut entry);
        while more != 0 {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE, 0, entry.th32ProcessID);
            if !process.is_null() {
                let same = image(process).and_then(|p| std::fs::canonicalize(p).ok()).is_some_and(|p| p == exe);
                if same && command_line(process).is_some_and(|l| is_watch(&l)) && TerminateProcess(process, 0) != 0 { ended += 1; }
                CloseHandle(process);
            }
            more = Process32NextW(all, &mut entry);
        }
        CloseHandle(all);
    }
    ended
}

/// Return the path of the program `process` runs, or `None` when Windows does not tell it.
///
/// # Safety
/// `process` must be an open handle with `PROCESS_QUERY_LIMITED_INFORMATION`.
#[cfg(windows)]
unsafe fn image(process: windows_sys::Win32::Foundation::HANDLE) -> Option<String> {
    let mut path = vec![0u16; 32768];
    let mut len = path.len() as u32;
    let ok = windows_sys::Win32::System::Threading::QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut len);
    (ok != 0).then(|| String::from_utf16_lossy(&path[..len as usize]))
}

/// Return the command line `process` was started with, or `None` when Windows does not tell it.
///
/// # Safety
/// `process` must be an open handle with `PROCESS_QUERY_LIMITED_INFORMATION`.
#[cfg(windows)]
unsafe fn command_line(process: windows_sys::Win32::Foundation::HANDLE) -> Option<String> {
    use windows_sys::Wdk::System::Threading::{NtQueryInformationProcess, ProcessCommandLineInformation};
    use windows_sys::Win32::Foundation::UNICODE_STRING;
    let mut buf = vec![0u64; 8192 + 2];
    let mut len = 0u32;
    let status = NtQueryInformationProcess(process, ProcessCommandLineInformation, buf.as_mut_ptr() as *mut _, (buf.len() * 8) as u32, &mut len);
    if status < 0 { return None; }
    let text = &*(buf.as_ptr() as *const UNICODE_STRING);
    if text.Buffer.is_null() { return None; }
    Some(String::from_utf16_lossy(std::slice::from_raw_parts(text.Buffer, text.Length as usize / 2)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_watch_verb_of_anyfeedback_is_a_watch() {
        assert!(is_watch(r#""C:\Users\a b\.anyfeedback\bin\anyfeedback.exe" watch --chat x"#));
        assert!(is_watch(r"C:\bin\anyfeedback.exe  watch"));
        assert!(!is_watch(r#""C:\bin\anyfeedback.exe" serve"#));
        assert!(!is_watch(r#""C:\bin\anyfeedback.exe" reply --text "watch it""#));
        assert!(!is_watch(r"C:\bin\other.exe watch"));
    }

    #[test]
    fn only_versions_before_2_9_3_are_old() {
        assert!(is_old("anyfeedback 2.8.0\r\n"));
        assert!(!is_old("anyfeedback 2.9.3"));
        assert!(!is_old("anyfeedback 2.11.0"));
        assert!(!is_old(""));
        assert!(!is_old("not a version"));
    }

    #[test]
    fn agents_are_not_offered_the_installer_verbs() {
        for name in ["stop", "stop_old_watches", "stop-old-watches"] {
            assert!(crate::mcp::argv(name, &serde_json::Map::new()).is_none(), "{name}");
            assert!(crate::mcp::tools().iter().all(|t| t["name"] != name), "{name}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn ends_the_watches_of_that_program_and_nothing_else() {
        use std::process::{Command, Stdio};
        let dir = std::env::temp_dir().join(format!("af-watches-{}", std::process::id()));
        let start = |folder: &str, verb: &str| {
            let exe = dir.join(folder).join("anyfeedback.exe");
            std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
            if !exe.exists() { std::fs::copy(std::env::var("ComSpec").unwrap(), &exe).unwrap(); }
            Command::new(exe).arg(verb).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap()
        };
        let (mut watch, mut serve, mut other) = (start("a", "watch"), start("a", "serve"), start("b", "watch"));
        std::thread::sleep(std::time::Duration::from_millis(500));
        let alive = |c: &mut std::process::Child| c.try_wait().unwrap().is_none();
        let before = [alive(&mut watch), alive(&mut serve), alive(&mut other)];
        let ended = end(&dir.join("a").join("anyfeedback.exe"));
        let _ = watch.wait();
        let after = [alive(&mut serve), alive(&mut other)];
        for c in [&mut serve, &mut other] { let _ = c.kill(); let _ = c.wait(); }
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!((before, ended, after), ([true; 3], 1, [true; 2]));
    }
}
