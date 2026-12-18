//! Local provider credentials. Never put key material in argv, notices or debug output.
use std::{
    env, fs, io,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Clone, Copy)]
pub enum Provider {
    Pexels,
    Veo,
}

pub struct Secret(String);

impl Secret {
    pub fn inject(self, cmd: &mut Command, provider: Provider) {
        cmd.env(provider.name(), self.0);
    }
}

fn config() -> Option<PathBuf> {
    env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|p| p.join(".config"))
        })
        .map(|p| p.join("clipnic/keys"))
}

fn valid(value: &str) -> bool {
    (1..=4096).contains(&value.len())
        && value
            .bytes()
            .all(|b| b.is_ascii_graphic() && !matches!(b, b'"' | b'\\' | b'\''))
}

impl Provider {
    pub fn name(self) -> &'static str {
        match self {
            Self::Pexels => "PEXELS_API_KEY",
            Self::Veo => "GEMINI_API_KEY",
        }
    }

    fn environment(self) -> Option<String> {
        let read = |name| env::var(name).ok().filter(|s| !s.trim().is_empty());
        read(self.name()).or_else(|| match self {
            Self::Veo => read("GOOGLE_AI_API_KEY"),
            Self::Pexels => None,
        })
    }

    #[cfg(unix)]
    fn saved(self) -> Option<String> {
        use io::Read as _;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let mut file = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(config()?.join(self.name()))
            .ok()?;
        let meta = file.metadata().ok()?;
        if !meta.is_file() || meta.permissions().mode() & 0o777 != 0o600 || meta.len() > 4096 {
            return None;
        }
        let mut value = String::new();
        file.read_to_string(&mut value).ok()?;
        valid(&value).then_some(value)
    }

    #[cfg(not(unix))]
    fn saved(self) -> Option<String> {
        None
    }

    pub fn resolve(self) -> Option<Secret> {
        self.environment().or_else(|| self.saved()).map(Secret)
    }

    pub fn status(self) -> &'static str {
        if self.environment().is_some() {
            "•••••••• (environment)"
        } else if self.saved().is_some() {
            "•••••••• (saved)"
        } else {
            "No local key"
        }
    }

    pub fn save(self, value: &str, vault: &Path) -> io::Result<()> {
        let value = value.trim();
        if !valid(value) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let dir = config().ok_or(io::ErrorKind::NotFound)?;
        #[cfg(unix)]
        {
            use io::Write as _;
            use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&dir)?;
            let dir = dir.canonicalize()?;
            if dir.starts_with(vault.canonicalize()?) {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            let tmp = dir.join(ulid::Ulid::new().to_string());
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&tmp)?;
            let result = file
                .write_all(value.as_bytes())
                .and_then(|()| fs::rename(&tmp, dir.join(self.name())));
            if result.is_err() {
                let _ = fs::remove_file(tmp);
            }
            result
        }
        #[cfg(not(unix))]
        {
            let _ = (dir, vault);
            Err(io::ErrorKind::Unsupported.into())
        }
    }
}
