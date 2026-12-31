//! The progress and the cancellation of an operation.

use std::{
    fmt,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use crate::Error;

/// The shortest time between two reports. A window cannot show more.
const REPORT_INTERVAL: Duration = Duration::from_millis(50);

/// Reports the progress of an operation, and cancels it.
#[derive(Clone, Default)]
pub struct Control {
    is_canceled: Arc<AtomicBool>,
    on_progress: Option<Arc<dyn Fn(Progress) + Send + Sync>>,
}

/// The progress of an operation.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    /// The number of finished bytes.
    pub bytes: u64,
    /// The number of all bytes. `None` means that nobody knows it.
    pub total_bytes: Option<u64>,
    /// The number of finished items.
    pub items: usize,
    /// The number of all items. `None` means that nobody knows it.
    pub total_items: Option<usize>,
    /// The average speed since the start.
    pub bytes_per_second: u64,
    /// The path of the current item.
    pub item: Option<String>,
}

impl Progress {
    /// Returns the finished share from 0 to 1.
    pub fn fraction(&self) -> Option<f32> {
        let total = self.total_bytes?;
        // A share needs no more precision.
        #[expect(clippy::cast_precision_loss)]
        (total > 0).then(|| (self.bytes as f32 / total as f32).min(1.0))
    }
}

impl Control {
    /// Creates a control that calls `on_progress` in the thread of the operation.
    pub fn new(on_progress: impl Fn(Progress) + Send + Sync + 'static) -> Self {
        Self {
            is_canceled: Arc::default(),
            on_progress: Some(Arc::new(on_progress)),
        }
    }

    /// Returns a control for the next step of an operation. The step reports its progress
    /// after the finished part in `done`, and all totals become those of `done`.
    pub(crate) fn next_step(&self, done: Progress) -> Self {
        let on_progress = self.on_progress.clone().map(|on_progress| {
            let report = move |progress: Progress| {
                on_progress(Progress {
                    bytes: done.bytes.saturating_add(progress.bytes),
                    items: done.items + progress.items,
                    total_bytes: done.total_bytes,
                    total_items: done.total_items,
                    ..progress
                });
            };
            Arc::new(report) as Arc<dyn Fn(Progress) + Send + Sync>
        });
        Self {
            is_canceled: self.flag(),
            on_progress,
        }
    }

    /// Ends the operation as soon as possible.
    pub fn cancel(&self) {
        self.is_canceled.store(true, Ordering::Relaxed);
    }

    /// Returns whether [`Self::cancel`] was called.
    pub fn is_canceled(&self) -> bool {
        self.is_canceled.load(Ordering::Relaxed)
    }

    /// Returns the flag for an encoder that checks it.
    pub(crate) fn flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.is_canceled)
    }

    pub(crate) fn check(&self) -> Result<(), Error> {
        if self.is_canceled() {
            Err(Error::Canceled)
        } else {
            Ok(())
        }
    }
}

impl fmt::Debug for Control {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Control")
            .field("is_canceled", &self.is_canceled())
            .finish_non_exhaustive()
    }
}

/// Counts the finished work, and reports it from time to time.
pub(crate) struct Meter {
    control: Control,
    progress: Progress,
    /// The position in the archive. The meter shows it if the size of the content
    /// is unknown.
    input: Option<Arc<AtomicU64>>,
    start: Instant,
    last_report: Option<Instant>,
}

impl Meter {
    pub fn new(control: &Control, total_bytes: Option<u64>, total_items: Option<usize>) -> Self {
        Self {
            control: control.clone(),
            progress: Progress {
                total_bytes,
                total_items,
                ..Progress::default()
            },
            input: None,
            start: Instant::now(),
            last_report: None,
        }
    }

    /// Creates a meter that shows the position in the archive.
    pub fn of_input(
        control: &Control,
        input: Arc<AtomicU64>,
        length: u64,
        total_items: Option<usize>,
    ) -> Self {
        Self {
            input: Some(input),
            ..Self::new(control, Some(length), total_items)
        }
    }

    /// Starts an item. The name is only necessary for a report.
    pub fn start_item(&mut self, path: impl FnOnce() -> String) -> Result<(), Error> {
        self.control.check()?;
        if self.is_due() {
            self.progress.item = Some(path());
            self.report();
        }
        Ok(())
    }

    pub fn finish_item(&mut self) {
        self.progress.items += 1;
    }

    /// Counts finished bytes.
    pub fn advance(&mut self, bytes: usize) -> Result<(), Error> {
        self.control.check()?;
        self.progress.bytes += bytes as u64;
        if self.is_due() {
            self.report();
        }
        Ok(())
    }

    /// Reports the final state.
    pub fn finish(&mut self) {
        self.progress.item = None;
        self.report();
        if let (Some(on_progress), Some(total)) =
            (&self.control.on_progress, self.progress.total_bytes)
            && self.input.is_some()
        {
            // The last bytes of an archive are often only padding.
            on_progress(Progress {
                bytes: total,
                ..self.progress.clone()
            });
        }
    }

    fn is_due(&self) -> bool {
        self.control.on_progress.is_some()
            && self
                .last_report
                .is_none_or(|last| last.elapsed() >= REPORT_INTERVAL)
    }

    fn report(&mut self) {
        let Some(on_progress) = &self.control.on_progress else {
            return;
        };
        if let Some(input) = &self.input {
            self.progress.bytes = input.load(Ordering::Relaxed);
        }
        let milliseconds = u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.progress.bytes_per_second =
            self.progress.bytes.saturating_mul(1000) / milliseconds.max(1);
        on_progress(self.progress.clone());
        self.last_report = Some(Instant::now());
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    #[test]
    fn the_last_report_is_complete() {
        let reports = Arc::new(Mutex::new(Vec::new()));
        let control = {
            let reports = Arc::clone(&reports);
            Control::new(move |progress| reports.lock().unwrap().push(progress))
        };
        let mut meter = Meter::new(&control, Some(10), Some(1));
        meter.start_item(|| "a".to_owned()).unwrap();
        meter.advance(4).unwrap();
        meter.advance(6).unwrap();
        meter.finish_item();
        meter.finish();
        let reports = reports.lock().unwrap();
        assert_eq!(reports[0].item.as_deref(), Some("a"));
        let last = reports.last().unwrap();
        assert_eq!((last.bytes, last.items), (10, 1));
        assert_eq!(last.fraction(), Some(1.0));
        assert!(reports.len() < 4, "the meter skips frequent reports");
    }

    #[test]
    fn a_canceled_operation_ends() {
        let control = Control::default();
        let mut meter = Meter::new(&control, None, None);
        meter.advance(1).unwrap();
        control.clone().cancel();
        assert!(matches!(meter.advance(1), Err(Error::Canceled)));
        assert!(matches!(
            meter.start_item(String::new),
            Err(Error::Canceled)
        ));
    }

    #[test]
    fn a_share_needs_a_total() {
        assert_eq!(Progress::default().fraction(), None);
        let empty = Progress {
            total_bytes: Some(0),
            ..Progress::default()
        };
        assert_eq!(empty.fraction(), None);
    }
}
