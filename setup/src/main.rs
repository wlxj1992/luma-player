//! Optional first-run dependency installer. The parent owns the consent UI.
#![windows_subsystem = "windows"]

use sevenz_rust2::{ArchiveReader, Password};
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Cursor, Read, Seek};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{self, Command, ExitCode, Stdio};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Security::Cryptography::{
    BCryptCreateHash, BCryptDestroyHash, BCryptFinishHash, BCryptHashData, BCRYPT_HASH_HANDLE,
    BCRYPT_SHA256_ALG_HANDLE,
};
use windows_sys::Win32::Storage::FileSystem::{
    MoveFileExW, FILE_SHARE_DELETE, MOVEFILE_WRITE_THROUGH,
};
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

const ARCHIVE: &str = "mpv-dev-x86_64-20261210-git-afd386480c.7z";
const URL: &str = "https://github.com/shinchiro/mpv-winbuild-cmake/releases/download/20261210/mpv-dev-x86_64-20261210-git-afd386480c.7z";
const API: &str =
    "https://api.github.com/repos/shinchiro/mpv-winbuild-cmake/releases/assets/858006627";
const ARCHIVE_LEN: u64 = 32_156_873;
const ARCHIVE_SHA: &str = "9f7cb0c52e4e1297aa5ab2e33fe59273b81646a8d93b9361042d8d4c875d3af5";
const DLL: &str = "libmpv-2.dll";
const DLL_LEN: u64 = 123_267_584;
const DLL_SHA: &str = "0cdea144d82472c0fa7b74e6184d30cbea123d2bcad9f4f8dec9bded4fccb62a";

struct Hash(BCRYPT_HASH_HANDLE);

impl Drop for Hash {
    fn drop(&mut self) {
        unsafe { BCryptDestroyHash(self.0) };
    }
}

// Delegate SHA-256 to Windows CNG. Both the archive and the staged file are
// checked, so the DLL can be streamed to disk without a second full-size buffer.
fn digest(mut source: impl Read) -> io::Result<String> {
    let mut hash = null_mut();
    let ok = unsafe {
        BCryptCreateHash(
            BCRYPT_SHA256_ALG_HANDLE,
            &mut hash,
            null_mut(),
            0,
            null(),
            0,
            0,
        )
    };
    if ok < 0 {
        return Err(io::Error::other("SHA-256 initialization failed"));
    }
    let hash = Hash(hash);
    let mut chunk = [0; 65536];
    loop {
        let n = source.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        if unsafe { BCryptHashData(hash.0, chunk.as_ptr(), n as u32, 0) } < 0 {
            return Err(io::Error::other("SHA-256 update failed"));
        }
    }
    let mut bytes = [0; 32];
    if unsafe { BCryptFinishHash(hash.0, bytes.as_mut_ptr(), 32, 0) } < 0 {
        return Err(io::Error::other("SHA-256 calculation failed"));
    }
    Ok(bytes.iter().map(|v| format!("{v:02x}")).collect())
}

fn curl() -> io::Result<PathBuf> {
    let mut folder = [0u16; 512];
    let n = unsafe { GetSystemDirectoryW(folder.as_mut_ptr(), folder.len() as u32) } as usize;
    if n == 0 || n >= folder.len() {
        return Err(io::Error::last_os_error());
    }
    Ok(PathBuf::from(OsString::from_wide(&folder[..n])).join("curl.exe"))
}

fn download(url: &str) -> io::Result<Vec<u8>> {
    // Suppress user curl configuration and prevent HTTP downgrades on GitHub redirects.
    let mut child = Command::new(curl()?)
        .args([
            "--disable",
            "--silent",
            "--fail",
            "--location",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--max-redirs",
            "5",
            "--connect-timeout",
            "10",
            "--max-time",
            "100",
            "--max-filesize",
            &ARCHIVE_LEN.to_string(),
            "--user-agent",
            concat!("Luma-Setup/", env!("CARGO_PKG_VERSION")),
            "--header",
            "Accept: application/octet-stream",
            "--output",
            "-",
            "--url",
            url,
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut data = Vec::with_capacity(ARCHIVE_LEN as usize + 1);
    let result = child
        .stdout
        .take()
        .unwrap()
        .take(ARCHIVE_LEN + 1)
        .read_to_end(&mut data);
    if result.is_err() || data.len() as u64 > ARCHIVE_LEN {
        let _ = child.kill();
    }
    if !child.wait()?.success() {
        return Err(io::Error::other("download failed"));
    }
    result?;
    verify_archive(data)
}

fn verify_archive(data: Vec<u8>) -> io::Result<Vec<u8>> {
    if data.len() as u64 != ARCHIVE_LEN || digest(data.as_slice())? != ARCHIVE_SHA {
        return Err(io::Error::other("unexpected archive"));
    }
    Ok(data)
}

fn obtain(dir: &Path) -> io::Result<Vec<u8>> {
    let local = dir.join(ARCHIVE);
    if local.try_exists()? {
        // An explicitly supplied, invalid offline package fails closed.
        let mut data = Vec::with_capacity(ARCHIVE_LEN as usize + 1);
        File::open(local)?
            .take(ARCHIVE_LEN + 1)
            .read_to_end(&mut data)?;
        return verify_archive(data);
    }
    // Restart each retry with a new bounded buffer. Never concatenate partial transfers.
    download(URL)
        .or_else(|_| download(URL))
        .or_else(|_| download(API))
}

fn verify_dll(file: &mut File) -> io::Result<()> {
    file.rewind()?;
    if file.metadata()?.len() != DLL_LEN || digest(file)? != DLL_SHA {
        return Err(io::Error::other("unexpected DLL"));
    }
    Ok(())
}

fn extract(data: Vec<u8>, file: &mut File) -> io::Result<()> {
    let mut archive = ArchiveReader::new(Cursor::new(data), Password::empty())
        .map_err(|_| io::Error::other("invalid archive"))?;
    archive
        .for_each_entries(|entry, stream| {
            // Entry names never become output paths. Only accept the exact root member.
            if entry.name == DLL && entry.has_stream && !entry.is_directory && entry.size == DLL_LEN
            {
                io::copy(&mut stream.take(DLL_LEN + 1), file)?;
                return Ok(false);
            }
            Ok(true)
        })
        .map_err(|_| io::Error::other("extraction failed"))?;
    file.sync_all()?;
    verify_dll(file)
}

fn publish(stage: &Path, dest: &Path) -> io::Result<()> {
    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<u16>>();
    // One same-directory move, deliberately without MOVEFILE_REPLACE_EXISTING.
    if unsafe {
        MoveFileExW(
            wide(stage).as_ptr(),
            wide(dest).as_ptr(),
            MOVEFILE_WRITE_THROUGH,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn install(dir: &Path) -> io::Result<()> {
    let dest = dir.join(DLL);
    if dest.try_exists()? {
        return verify_dll(&mut File::open(dest)?);
    }
    let stage = dir.join(format!(".luma-decoder-{}.tmp", process::id()));
    let mut file = OpenOptions::new()
        .create_new(true)
        .read(true)
        .write(true)
        .share_mode(FILE_SHARE_DELETE)
        .open(&stage)?;
    let result = obtain(dir)
        .and_then(|data| extract(data, &mut file))
        .and_then(|_| publish(&stage, &dest));
    drop(file);
    if result.is_err() {
        let _ = fs::remove_file(stage);
    }
    result
}

fn main() -> ExitCode {
    let status = std::env::current_exe().and_then(|path| {
        let dir = path
            .parent()
            .ok_or_else(|| io::Error::other("missing program directory"))?;
        install(dir)
    });
    if status.is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
