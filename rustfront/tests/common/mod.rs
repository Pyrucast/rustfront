//! The helpers shared by the test binaries of this directory: the
//! compilation of the test behaviours of `tests/behaviours` with `mfront`.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

/// The library `name` (`Behaviour` for the behaviours and models,
/// `GenericMaterialLaw` for the material properties), compiled by `mfront`,
/// once per test binary, from every source of `tests/behaviours`.
pub fn library(name: &str) -> PathBuf {
    static DIRECTORY: OnceLock<PathBuf> = OnceLock::new();
    let directory = DIRECTORY.get_or_init(|| {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("behaviours");
        std::fs::create_dir_all(&dir).unwrap();
        let sources = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/behaviours");
        let sources = std::fs::read_dir(sources)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|e| e == "mfront"));
        let output = Command::new("mfront")
            .args(["--obuild", "--interface=generic"])
            .args(sources)
            .current_dir(&dir)
            .output()
            .unwrap_or_else(|e| {
                panic!(
                    "cannot run `mfront` ({e}): these tests need MFront (TFEL ≥ 5.2.0) in the PATH"
                )
            });
        assert!(
            output.status.success(),
            "mfront failed:\n{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        dir.join("src")
    });
    let (prefix, suffix) = (std::env::consts::DLL_PREFIX, std::env::consts::DLL_SUFFIX);
    directory.join(format!("{prefix}{name}{suffix}"))
}
