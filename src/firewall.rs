//! Windows Firewall inbound rule for this exe (UAC-elevated netsh).

use std::os::windows::process::CommandExt;
use std::process::Command;

const RULE: &str = "diskurt";

pub fn rule_exists() -> bool {
    Command::new("netsh")
        .args(["advfirewall", "firewall", "show", "rule", &format!("name={RULE}")])
        .creation_flags(0x0800_0000)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Replaces the rule with one allowing all inbound traffic to the current exe. Blocks until done.
pub fn install() -> anyhow::Result<()> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
    use windows_sys::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};

    let exe = std::env::current_exe()?.to_string_lossy().to_string();
    let params = format!(
        "/c netsh advfirewall firewall delete rule name={RULE} & \
         netsh advfirewall firewall add rule name={RULE} dir=in action=allow program=\"{exe}\" enable=yes profile=any protocol=tcp & \
         netsh advfirewall firewall add rule name={RULE} dir=in action=allow program=\"{exe}\" enable=yes profile=any protocol=udp"
    );
    let (verb, file, params) = (wide("runas"), wide("cmd.exe"), wide(&params));
    unsafe {
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        info.lpParameters = params.as_ptr();
        info.nShow = 0; // SW_HIDE
        if ShellExecuteExW(&mut info) == 0 {
            anyhow::bail!("elevation cancelled");
        }
        if !info.hProcess.is_null() {
            WaitForSingleObject(info.hProcess, INFINITE);
            let mut code = 0u32;
            GetExitCodeProcess(info.hProcess, &mut code);
            CloseHandle(info.hProcess);
        }
    }
    if rule_exists() {
        Ok(())
    } else {
        anyhow::bail!("rule was not created")
    }
}
