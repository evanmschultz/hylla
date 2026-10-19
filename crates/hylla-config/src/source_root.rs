use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum SourceRootError {
    #[error("CARGO_MANIFEST_DIR is required to locate the test package: {0}")]
    ManifestEnv(#[from] std::env::VarError),
    #[error("source root must be absolute: {0}")]
    Relative(PathBuf),
    #[error("reading {path}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("parsing {path}: {source}")]
    Parse {
        path: PathBuf,
        source: toml::de::Error,
    },
    #[error("no Hylla workspace at or above {0}")]
    Missing(PathBuf),
}

pub fn test_package_dir_str() -> &'static str {
    static ROOT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    ROOT.get_or_init(|| {
        test_package_dir()
            .expect("test runner must supply an absolute CARGO_MANIFEST_DIR")
            .into_os_string()
            .into_string()
            .expect("test package path must be UTF-8")
    })
}

pub fn test_package_dir() -> Result<PathBuf, SourceRootError> {
    let path = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR")?);
    if !path.is_absolute() {
        return Err(SourceRootError::Relative(path));
    }
    Ok(path)
}

pub fn test_workspace_root() -> Result<PathBuf, SourceRootError> {
    workspace_root_from(&test_package_dir()?)
}

pub fn active_workspace_root() -> Result<PathBuf, SourceRootError> {
    let cwd = std::env::current_dir().map_err(|source| SourceRootError::Read {
        path: PathBuf::from("."),
        source,
    })?;
    workspace_root_from(&cwd)
}

pub fn workspace_root_from(start: &Path) -> Result<PathBuf, SourceRootError> {
    if !start.is_absolute() {
        return Err(SourceRootError::Relative(start.to_path_buf()));
    }
    for dir in start.ancestors() {
        let path = dir.join("Cargo.toml");
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                let doc = text
                    .parse::<toml::Table>()
                    .map_err(|source| SourceRootError::Parse {
                        path: path.clone(),
                        source,
                    })?;
                if doc.contains_key("workspace")
                    && dir.join("crates/hylla-config/Cargo.toml").is_file()
                {
                    return Ok(dir.to_path_buf());
                }
            }
            Err(source) if source.kind() == std::io::ErrorKind::NotFound => {}
            Err(source) => return Err(SourceRootError::Read { path, source }),
        }
        if dir.join(".git").exists() {
            break;
        }
    }
    Err(SourceRootError::Missing(start.to_path_buf()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_the_calling_package_workspace() {
        let root = test_workspace_root().expect("runtime test workspace");
        assert!(root.join("crates/hylla-config/Cargo.toml").is_file());
        assert!(
            test_package_dir()
                .expect("runtime package")
                .starts_with(root)
        );
    }

    #[test]
    fn manifest_environment_errors_remain_typed_in_subprocesses() {
        const CHILD: &str = "HYLLA_TEST_SOURCE_ROOT_ENV_CHILD";
        const NAME: &str =
            "source_root::tests::manifest_environment_errors_remain_typed_in_subprocesses";
        const CHECKED: &str = "child-manifest-error-checked";
        let _env = crate::lock_env();
        if let Some(case) = std::env::var_os(CHILD) {
            let error = test_package_dir().expect_err("invalid manifest environment");
            match case.to_str().expect("case") {
                "missing" => assert!(matches!(
                    error,
                    SourceRootError::ManifestEnv(std::env::VarError::NotPresent)
                )),
                "relative" => assert!(matches!(
                    error,
                    SourceRootError::Relative(path) if path == Path::new("relative")
                )),
                "non-unicode" => assert!(matches!(
                    error,
                    SourceRootError::ManifestEnv(std::env::VarError::NotUnicode(value))
                        if Some(&value) == std::env::var_os("CARGO_MANIFEST_DIR").as_ref()
                )),
                other => panic!("unknown child case: {other}"),
            }
            println!("{CHECKED}");
            return;
        }
        let cwd = tempfile::tempdir().expect("isolated cwd");
        let cases = [
            ("missing", None),
            ("relative", Some(std::ffi::OsString::from("relative"))),
        ];
        #[cfg(unix)]
        let cases = {
            use std::os::unix::ffi::OsStringExt;
            let mut cases = cases.to_vec();
            cases.push((
                "non-unicode",
                Some(std::ffi::OsString::from_vec(vec![0xff])),
            ));
            cases
        };
        for (case, value) in cases {
            let mut cmd = std::process::Command::new(std::env::current_exe().expect("test binary"));
            cmd.args(["--exact", NAME, "--nocapture", "--test-threads=1"])
                .current_dir(cwd.path())
                .env(CHILD, case)
                .env_remove("CARGO_MANIFEST_DIR");
            if let Some(value) = value {
                cmd.env("CARGO_MANIFEST_DIR", value);
            }
            let out = cmd.output().expect("child runs");
            let said = format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            assert!(
                out.status.success() && said.contains(CHECKED),
                "{case}: {said}"
            );
        }
    }

    #[test]
    fn refuses_missing_relative_and_invalid_roots() {
        let temp = tempfile::tempdir().expect("tempdir");
        assert!(matches!(
            workspace_root_from(temp.path()),
            Err(SourceRootError::Missing(_))
        ));
        assert!(matches!(
            workspace_root_from(Path::new("relative")),
            Err(SourceRootError::Relative(_))
        ));
        std::fs::write(temp.path().join("Cargo.toml"), "[broken").expect("manifest");
        assert!(matches!(
            workspace_root_from(temp.path()),
            Err(SourceRootError::Parse { .. })
        ));
    }

    #[test]
    fn repository_boundary_prevents_an_unrelated_parent_workspace() {
        let temp = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(temp.path().join("crates/hylla-config")).expect("crate");
        std::fs::write(temp.path().join("Cargo.toml"), "[workspace]\n").expect("workspace");
        std::fs::write(temp.path().join("crates/hylla-config/Cargo.toml"), "")
            .expect("crate manifest");
        let nested = temp.path().join("nested");
        std::fs::create_dir_all(nested.join(".git")).expect("repository");
        assert_eq!(
            workspace_root_from(temp.path()).expect("control"),
            temp.path()
        );
        assert!(matches!(
            workspace_root_from(&nested),
            Err(SourceRootError::Missing(_))
        ));
    }
}
