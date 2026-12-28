//! Per-path, per-content parser cache. A stale, unreadable or damaged entry
//! is just a miss. Resolution always uses the current set of files.
use super::bindings::{self, Unit};
use crate::ast::Lang;
use anyhow::Result;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
};

#[derive(Default)]
pub(super) struct Cache {
    dir: Option<PathBuf>,
    hits: AtomicUsize,
    misses: AtomicUsize,
}

impl Cache {
    pub fn new(repo: &Path) -> Self {
        let mut cache = Self::default();
        if std::env::var_os("GIT_IMPACT_NO_CACHE").is_none() {
            if let Ok(dir) = crate::git::git_dir(repo) {
                let dir = dir.join("git-impact-v1");
                if (dir.is_dir() || fs::create_dir(&dir).is_ok()) && !dir.is_symlink() {
                    cache.dir = Some(dir);
                }
            }
        }
        cache
    }

    pub fn parse(&self, file: &str, source: &str, lang: Lang) -> Result<Unit> {
        let Some(dir) = &self.dir else {
            return bindings::parse(file, source, lang);
        };
        let path = dir.join(blake3::hash(file.as_bytes()).to_hex().as_str());
        let digest = blake3::hash(source.as_bytes());
        if let Ok(data) = fs::read(&path) {
            if data.len() >= 64
                && data[..32] == digest.as_bytes()[..]
                && data[32..64] == blake3::hash(&data[64..]).as_bytes()[..]
            {
                if let Ok(unit) = serde_json::from_slice(&data[64..]) {
                    self.hits.fetch_add(1, Relaxed);
                    return Ok(unit);
                }
            }
        }
        self.misses.fetch_add(1, Relaxed);
        let unit = bindings::parse(file, source, lang)?;
        // Atomic replacement prevents concurrent readers seeing partial data.
        // This is disposable derived data. Failed writes never block analysis.
        let _ = (|| -> Result<()> {
            let bytes = serde_json::to_vec(&unit)?;
            let mut temp = tempfile::NamedTempFile::new_in(dir)?;
            temp.write_all(digest.as_bytes())?;
            temp.write_all(blake3::hash(&bytes).as_bytes())?;
            temp.write_all(&bytes)?;
            temp.persist(path)?;
            Ok(())
        })();
        Ok(unit)
    }
}

impl Drop for Cache {
    fn drop(&mut self) {
        if std::env::var_os("GIT_IMPACT_CACHE_STATS").is_some() {
            eprintln!(
                "git-impact cache enabled={} hits={} misses={}",
                self.dir.is_some(),
                self.hits.load(Relaxed),
                self.misses.load(Relaxed)
            );
        }
    }
}
