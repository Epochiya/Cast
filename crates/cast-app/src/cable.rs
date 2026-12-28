//! "Install VB-CABLE" button: downloads VB-Audio's own package from their site, checks who signed the
//! setup, and opens it. Cast does not ship VB-CABLE, and the user sees and clicks VB-Audio's own setup.

use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const PACKAGE_URL: &str = "https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack46.zip";
const SETUP: &str = "VBCABLE_Setup_x64.exe";
/// The package is 1.3 MB.
const MAX_BYTES: u64 = 20 * 1024 * 1024;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Checks the signature, then opens the setup with the Windows admin prompt and waits for it.
/// The signer is VB-Audio's author; the number is his business registration, as Windows verified it.
const RUN_SETUP: &str = r#"
$ErrorActionPreference = 'Stop'
$exe = $env:CAST_VBCABLE_SETUP
$sig = Get-AuthenticodeSignature -LiteralPath $exe
$who = $sig.SignerCertificate.Subject
if ($sig.Status -ne 'Valid' -or $who -notmatch '(^|, )CN=BUREL VINCENT' -or $who -notmatch '(^|, )SERIALNUMBER=423 734 177(,|$)') { exit 10 }
try { Start-Process -FilePath $exe -WorkingDirectory (Split-Path $exe) -Verb RunAs -Wait } catch { exit 11 }
exit 0
"#;

static BUSY: AtomicBool = AtomicBool::new(false);

/// Returns when VB-Audio's setup is closed. The cable usually appears after a restart.
#[tauri::command(async)]
pub fn install_cable() -> Result<(), String> {
    if BUSY.swap(true, Ordering::AcqRel) {
        return Err("The VB-CABLE setup is already open.".into());
    }
    let dir = std::env::temp_dir().join(format!("cast-vbcable-{}", std::process::id()));
    let done = install(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    BUSY.store(false, Ordering::Release);
    done
}

fn install(dir: &Path) -> Result<(), String> {
    let io = |e: std::io::Error| format!("Couldn't unpack VB-CABLE: {e}");
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir(dir).map_err(io)?; // fails if someone else made it
    let zip = dir.join("package.zip");
    std::fs::write(&zip, download()?).map_err(io)?;
    let files = dir.join("files");
    std::fs::create_dir(&files).map_err(io)?;
    // Windows 10 and later come with tar, which reads zip.
    let unpacked = hidden(system32("tar.exe")).arg("-xf").arg(&zip).arg("-C").arg(&files).status().map_err(io)?;
    let setup = files.join(SETUP);
    if !unpacked.success() || !setup.is_file() {
        return Err("Couldn't unpack VB-CABLE. Get it from vb-audio.com/Cable instead.".into());
    }
    let run = hidden(system32(r"WindowsPowerShell\v1.0\powershell.exe"))
        .args(["-NoProfile", "-NonInteractive", "-Command", RUN_SETUP])
        .env("CAST_VBCABLE_SETUP", &setup)
        // PowerShell 7's modules, if inherited, break Get-AuthenticodeSignature here.
        .env_remove("PSModulePath")
        .status()
        .map_err(|e| format!("Couldn't open the VB-CABLE setup: {e}"))?;
    outcome(run.code())
}

fn outcome(code: Option<i32>) -> Result<(), String> {
    match code {
        Some(0) => Ok(()),
        Some(10) => Err("The downloaded VB-CABLE setup isn't signed by VB-Audio, so Cast didn't open it.".into()),
        Some(11) => Err("VB-CABLE wasn't installed: Windows needs your approval to open its setup.".into()),
        _ => Err("Couldn't open the VB-CABLE setup. Get it from vb-audio.com/Cable instead.".into()),
    }
}

fn download() -> Result<Vec<u8>, String> {
    let failed = |e: String| format!("Couldn't download VB-CABLE ({e}). Check your internet, or get it from vb-audio.com/Cable.");
    // Generic on purpose: no version, machine or user details.
    let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(60)).https_only(true).user_agent("Cast").build();
    let answer = agent.get(PACKAGE_URL).call().map_err(|e| match e {
        ureq::Error::Status(code, _) => failed(format!("the site answered {code}")),
        ureq::Error::Transport(_) => failed("no connection".into()),
    })?;
    let mut bytes = Vec::new();
    answer.into_reader().take(MAX_BYTES).read_to_end(&mut bytes).map_err(|e| failed(e.to_string()))?;
    Ok(bytes)
}

fn system32(program: &str) -> PathBuf {
    PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into())).join("System32").join(program)
}

fn hidden(program: PathBuf) -> Command {
    let mut c = Command::new(program);
    c.creation_flags(CREATE_NO_WINDOW);
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_setup_not_signed_by_vb_audio_is_never_opened() {
        // Signed by Microsoft (or only through a catalog), and this unsigned test program.
        for exe in [system32("tar.exe"), std::env::current_exe().unwrap()] {
            let run = hidden(system32(r"WindowsPowerShell\v1.0\powershell.exe"))
                .args(["-NoProfile", "-NonInteractive", "-Command", RUN_SETUP])
                .env("CAST_VBCABLE_SETUP", &exe)
                .env_remove("PSModulePath")
                .status()
                .unwrap();
            assert_eq!(run.code(), Some(10), "{}", exe.display());
        }
        assert!(outcome(Some(10)).unwrap_err().contains("isn't signed"));
    }
}
