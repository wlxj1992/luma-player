//! File names from untrusted torrent metadata never become OS paths.
//! Map 64 KiB pages of each logical file to dense pages of one anonymous
//! delete-on-close file. Seeking to the end of a movie won't reserve the gap.

use anyhow::{Context, Result, ensure};
use librqbit::{
    ManagedTorrentShared, TorrentMetadata,
    storage::{BoxStorageFactory, StorageFactory, StorageFactoryExt, TorrentStorage},
};
use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};

const PAGE: u64 = 65536;

#[derive(Clone)]
pub struct CacheIn(pub PathBuf);

pub struct Cache(Mutex<Option<Spool>>);

struct Spool {
    file: File,
    pages: HashMap<(usize, u64), u64>,
}

impl StorageFactory for CacheIn {
    type Storage = Cache;

    fn create(&self, _: &ManagedTorrentShared, metadata: &TorrentMetadata) -> Result<Cache> {
        ensure!(metadata.file_infos.len() <= 50_000, "too many files");
        ensure!(
            metadata.lengths().default_piece_length() <= 32 * 1024 * 1024,
            "piece size"
        );
        Ok(Cache(Mutex::new(Some(Spool {
            file: tempfile::tempfile_in(&self.0)?,
            pages: HashMap::new(),
        }))))
    }

    fn clone_box(&self) -> BoxStorageFactory {
        self.clone().boxed()
    }
}

impl Cache {
    fn visit(
        &self,
        id: usize,
        mut offset: u64,
        len: usize,
        writing: bool,
        mut op: impl FnMut(&mut File, std::ops::Range<usize>) -> std::io::Result<()>,
    ) -> Result<()> {
        let mut guard = self.0.lock().ok().context("cache unavailable")?;
        let spool = guard.as_mut().context("cache closed")?;
        let mut start = 0;
        while start < len {
            let key = (id, offset / PAGE);
            let at = offset % PAGE;
            let page = if writing {
                let next = spool.pages.len() as u64;
                *spool.pages.entry(key).or_insert(next)
            } else {
                *spool.pages.get(&key).context("not cached")?
            };
            let n = (len - start).min((PAGE - at) as usize);
            spool.file.seek(SeekFrom::Start(page * PAGE + at))?;
            op(&mut spool.file, start..start + n)?;
            start += n;
            offset += n as u64;
        }
        Ok(())
    }
}

impl TorrentStorage for Cache {
    fn init(&mut self, _: &ManagedTorrentShared, _: &TorrentMetadata) -> Result<()> {
        Ok(())
    }
    fn pread_exact(&self, id: usize, offset: u64, buf: &mut [u8]) -> Result<()> {
        self.visit(id, offset, buf.len(), false, |file, r| {
            file.read_exact(&mut buf[r])
        })
    }
    fn pwrite_all(&self, id: usize, offset: u64, buf: &[u8]) -> Result<()> {
        self.visit(id, offset, buf.len(), true, |file, r| {
            file.write_all(&buf[r])
        })
    }
    fn ensure_file_length(&self, _: usize, _: u64) -> Result<()> {
        Ok(())
    }
    fn remove_file(&self, _: usize, _: &Path) -> Result<()> {
        Ok(())
    }
    fn remove_directory_if_empty(&self, _: &Path) -> Result<()> {
        Ok(())
    }
    fn take(&self) -> Result<Box<dyn TorrentStorage>> {
        let data = self.0.lock().ok().context("cache unavailable")?.take();
        Ok(Box::new(Self(Mutex::new(data))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sparse_seek_and_cache_transfer() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let cache = Cache(Mutex::new(Some(Spool {
            file: tempfile::tempfile_in(dir.path())?,
            pages: HashMap::new(),
        })));
        let offset = (1u64 << 39) - 4;
        cache.pwrite_all(5, offset, b"abcdefgh")?;
        cache.pwrite_all(3, offset, b"zyxwvuts")?;
        assert!(
            cache
                .0
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .file
                .metadata()?
                .len()
                <= 4 * PAGE
        );
        let owned = cache.take()?;
        let mut data = [0; 6];
        assert!(cache.pread_exact(3, offset, &mut data).is_err());
        owned.pread_exact(5, offset + 1, &mut data)?;
        assert_eq!(&data, b"bcdefg");
        owned.pread_exact(3, offset, &mut data)?;
        assert_eq!(&data, b"zyxwvu");
        drop(owned);
        assert_eq!(dir.path().read_dir()?.count(), 0);
        Ok(())
    }
}
