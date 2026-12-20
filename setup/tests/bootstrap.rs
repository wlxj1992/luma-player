//! All tests are offline. Opt in to the real archive test using LUMA_TEST_ARCHIVE.
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{self, Command};

const ARCHIVE: &str = "mpv-dev-x86_64-20261210-git-afd386480c.7z";
const DLL: &str = "libmpv-2.dll";

struct Fixture(PathBuf);
impl Fixture {
    fn new(label: &str) -> Self {
        let name = format!("Luma setup 测试-{}-{}", process::id(), label);
        let path = std::env::temp_dir().join(name);
        fs::create_dir(&path).unwrap();
        fs::copy(
            env!("CARGO_BIN_EXE_luma-setup"),
            path.join("luma-setup.exe"),
        )
        .unwrap();
        Fixture(path)
    }
    fn setup(&self) -> Command {
        Command::new(self.0.join("luma-setup.exe"))
    }
    fn assert_clean(&self) {
        for item in self.0.read_dir().unwrap().flatten() {
            assert!(matches!(
                item.file_name().to_str().unwrap(),
                ARCHIVE | DLL | "luma-setup.exe"
            ));
        }
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        for name in [DLL, ARCHIVE, "luma-setup.exe"] {
            let _ = fs::remove_file(self.0.join(name));
        }
        let _ = fs::remove_dir(&self.0);
    }
}

#[test]
fn invalid_offline_archive_is_rejected() {
    let dir = Fixture::new("bad");
    let archive = dir.0.join(ARCHIVE);
    fs::write(&archive, b"bad").unwrap();
    assert!(!dir.setup().status().unwrap().success());
    // Correct size but wrong digest.
    fs::File::create(&archive)
        .unwrap()
        .set_len(32_156_873)
        .unwrap();
    assert!(!dir.setup().status().unwrap().success());
    assert!(!dir.0.join(DLL).exists());
    dir.assert_clean();
}

#[test]
fn existing_file_is_not_replaced() {
    let dir = Fixture::new("existing");
    let path = dir.0.join(DLL);
    fs::write(&path, b"keep this").unwrap();
    assert!(!dir.setup().status().unwrap().success());
    assert_eq!(fs::read(path).unwrap(), b"keep this");
    dir.assert_clean();
}

#[test]
#[ignore = "requires LUMA_TEST_ARCHIVE pointing at the pinned .7z"]
fn concurrent_install_and_repeat() {
    let dir = Fixture::new("parallel");
    fs::copy(
        std::env::var_os("LUMA_TEST_ARCHIVE").unwrap(),
        dir.0.join(ARCHIVE),
    )
    .unwrap();
    let mut a = dir.setup().spawn().unwrap();
    let mut b = dir.setup().spawn().unwrap();
    let (first, second) = (a.wait().unwrap(), b.wait().unwrap());
    assert!(first.success() || second.success());
    let dll = dir.0.join(DLL);
    let original = fs::metadata(&dll).unwrap();
    assert_eq!(original.len(), 123_267_584);
    assert!(dir.setup().status().unwrap().success());
    assert_eq!(
        original.modified().unwrap(),
        fs::metadata(&dll).unwrap().modified().unwrap()
    );
    // A changed DLL must not be silently replaced, even with valid input on hand.
    let mut edit = fs::OpenOptions::new().write(true).open(&dll).unwrap();
    edit.write_all(b"XX").unwrap();
    drop(edit);
    assert!(!dir.setup().status().unwrap().success());
    dir.assert_clean();
}
