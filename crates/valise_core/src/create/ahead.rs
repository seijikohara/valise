//! Reads small files before an encoder needs them.
//!
//! macOS checks each file that a program opens. The check takes longer than the
//! compression of a small file, but many threads can wait for it at the same time.

use std::{
    collections::BTreeMap,
    fs::File,
    io::{Cursor, Read as _},
    sync::{Condvar, Mutex, MutexGuard, PoisonError},
    thread,
};

use super::{Source, SourceKind};
use crate::Error;

/// The largest file that the threads read into the memory, in bytes.
const LARGEST_FILE: u64 = 1 << 20;
/// The largest number of files that wait for the encoder.
const FILE_LIMIT: usize = 1024;
/// The largest size of the files that wait for the encoder, in bytes.
const BYTE_LIMIT: u64 = 64 << 20;
/// The number of threads. They mostly wait, so it does not depend on the processor.
pub const READER_THREADS: usize = 16;

/// The small files of an archive in their order.
pub struct ReadAhead<'a> {
    files: Vec<&'a Source>,
    state: Mutex<State>,
    /// A file is ready.
    is_ready: Condvar,
    /// The encoder took a file, or the work ended.
    has_space: Condvar,
}

#[derive(Default)]
struct State {
    /// The number of files that a thread reads or has read.
    started: usize,
    /// The number of files that the encoder has.
    taken: usize,
    /// The size of the files between the two numbers.
    bytes: u64,
    results: BTreeMap<usize, Result<Vec<u8>, Error>>,
    is_stopped: bool,
}

impl<'a> ReadAhead<'a> {
    /// Runs `encode` while other threads read the files. `encode` must take the files
    /// in the order of `sources`, and it can end before the last one.
    pub fn run<T>(sources: &'a [Source], encode: impl FnOnce(&Self) -> T) -> T {
        let files: Vec<&Source> = sources.iter().filter(|source| is_small(source)).collect();
        let threads = files.len().min(READER_THREADS);
        let ahead = Self {
            files,
            state: Mutex::default(),
            is_ready: Condvar::new(),
            has_space: Condvar::new(),
        };
        thread::scope(|scope| {
            for _ in 0..threads {
                scope.spawn(|| ahead.work());
            }
            // The guard also ends the threads after a panic.
            let _guard = StopGuard(&ahead);
            encode(&ahead)
        })
    }

    /// Returns the content of a file. `None` means that the file is too large.
    pub fn take(&self, source: &Source) -> Option<Result<Cursor<Vec<u8>>, Error>> {
        if !is_small(source) {
            return None;
        }
        let mut state = self.state();
        let index = state.taken;
        debug_assert!(
            std::ptr::eq(self.files[index], source),
            "the encoder changed the order"
        );
        loop {
            if let Some(result) = state.results.remove(&index) {
                state.taken += 1;
                state.bytes -= source.size();
                self.has_space.notify_one();
                return Some(result.map(Cursor::new));
            }
            state = self
                .is_ready
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn work(&self) {
        while let Some((index, source)) = self.next() {
            let result = read(source);
            self.state().results.insert(index, result);
            self.is_ready.notify_one();
        }
    }

    /// Waits for space, and returns the next file. `None` ends the thread.
    fn next(&self) -> Option<(usize, &'a Source)> {
        let is_full = |state: &mut State| {
            let count = state.started - state.taken;
            !state.is_stopped && (count >= FILE_LIMIT || state.bytes >= BYTE_LIMIT)
        };
        let mut state = self
            .has_space
            .wait_while(self.state(), is_full)
            .unwrap_or_else(PoisonError::into_inner);
        if state.is_stopped {
            return None;
        }
        let index = state.started;
        let source = *self.files.get(index)?;
        state.started += 1;
        state.bytes += source.size();
        Some((index, source))
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

struct StopGuard<'a, 'b>(&'a ReadAhead<'b>);

impl Drop for StopGuard<'_, '_> {
    fn drop(&mut self) {
        self.0.state().is_stopped = true;
        self.0.has_space.notify_all();
    }
}

fn is_small(source: &Source) -> bool {
    matches!(
        source.kind,
        SourceKind::File {
            size: 1..=LARGEST_FILE
        }
    )
}

/// Reads a file up to the known size. A smaller result is possible if another
/// program changed the file.
fn read(source: &Source) -> Result<Vec<u8>, Error> {
    let mut data = Vec::with_capacity(usize::try_from(source.size()).unwrap_or_default());
    File::open(&source.path)
        .and_then(|file| file.take(source.size()).read_to_end(&mut data))
        .map_err(Error::file(&source.path))?;
    Ok(data)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn source(folder: &std::path::Path, name: &str, size: u64) -> Source {
        Source {
            path: folder.join(name),
            name: name.to_owned(),
            kind: SourceKind::File { size },
            modified: jiff::Timestamp::UNIX_EPOCH,
            mode: 0o644,
        }
    }

    #[test]
    fn the_files_keep_their_order() {
        let folder = tempfile::tempdir().unwrap();
        // More files than the limit make the threads wait.
        let sources: Vec<Source> = (0..FILE_LIMIT + 100)
            .map(|number| {
                let name = number.to_string();
                fs::write(folder.path().join(&name), &name).unwrap();
                source(folder.path(), &name, name.len() as u64)
            })
            .collect();
        ReadAhead::run(&sources, |ahead| {
            for source in &sources {
                let data = ahead.take(source).unwrap().unwrap().into_inner();
                assert_eq!(data, source.name.as_bytes());
            }
        });
    }

    #[test]
    fn large_and_empty_files_stay_outside() {
        let folder = tempfile::tempdir().unwrap();
        let sources = [
            source(folder.path(), "large", LARGEST_FILE + 1),
            source(folder.path(), "empty", 0),
        ];
        ReadAhead::run(&sources, |ahead| {
            assert!(sources.iter().all(|source| ahead.take(source).is_none()));
        });
    }

    #[test]
    fn an_early_end_stops_the_threads() {
        let folder = tempfile::tempdir().unwrap();
        let sources: Vec<Source> = (0..FILE_LIMIT * 2)
            .map(|_| source(folder.path(), "missing", 1))
            .collect();
        ReadAhead::run(&sources, |ahead| {
            let result = ahead.take(&sources[0]).unwrap();
            assert!(matches!(result, Err(Error::File { .. })));
        });
    }
}
