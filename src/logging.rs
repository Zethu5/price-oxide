use log::{LevelFilter, Log, Metadata, Record};
use std::{
    fs::{self, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::{self, SyncSender, TrySendError},
    },
    thread,
    time::{Duration, Instant},
};

pub const FILE_NAME: &str = "activity.log";
const LIMIT: u64 = 256 * 1024;

const QUEUE_CAPACITY: usize = 256;
const ENQUEUE_CLOSED: usize = 1 << (usize::BITS - 1);
static LOGGER: OnceLock<Logger> = OnceLock::new();

struct Logger {
    queue: Arc<Queue>,
    dropped: Arc<AtomicUsize>,
    write_failed: Arc<AtomicBool>,
}

enum Event {
    Line(String),
    Flush(SyncSender<bool>),
}

struct Queue {
    sender: SyncSender<Event>,
    // The high bit closes the queue. The other bits count producers that are still active.
    state: AtomicUsize,
}

struct Reservation<'a>(&'a AtomicUsize);

impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Session {
    None,
    Start,
    Join,
}

pub struct Shutdown {
    queue: Arc<Queue>,
    _session: Option<fs::File>,
}

impl Shutdown {
    fn flush_pending(&self) -> bool {
        self.flush_until(Instant::now() + Duration::from_millis(500))
    }

    fn flush_until(&self, deadline: Instant) -> bool {
        let (done, flushed) = mpsc::sync_channel(1);
        self.queue.state.fetch_or(ENQUEUE_CLOSED, Ordering::AcqRel);
        while self.queue.state.load(Ordering::Acquire) != ENQUEUE_CLOSED {
            if Instant::now() >= deadline {
                return false;
            }
            thread::sleep(Duration::from_millis(5));
        }
        let mut event = Event::Flush(done);
        while Instant::now() < deadline {
            match self.queue.sender.try_send(event) {
                Ok(()) => {
                    return matches!(
                        flushed.recv_timeout(deadline.saturating_duration_since(Instant::now())),
                        Ok(true)
                    );
                }
                Err(TrySendError::Full(pending)) => {
                    event = pending;
                    thread::sleep(Duration::from_millis(5));
                }
                Err(_) => return false,
            }
        }
        false
    }
}

impl Drop for Shutdown {
    fn drop(&mut self) {
        if !self.flush_pending() {
            let _ = writeln!(
                io::stderr().lock(),
                "Activity log did not finish successfully before exit. Some entries may not have been saved."
            );
        }
    }
}

impl Logger {
    fn start(file: PathBuf, session: Session) -> io::Result<(Self, Shutdown)> {
        let lease = match session {
            Session::None => None,
            Session::Start | Session::Join => Some(claim_session(&file, session)?),
        };
        let (sender, incoming) = mpsc::sync_channel(QUEUE_CAPACITY);
        let queue = Arc::new(Queue {
            sender,
            state: AtomicUsize::new(0),
        });
        let shutdown = Shutdown {
            queue: Arc::clone(&queue),
            _session: lease,
        };
        let logger = Self {
            queue,
            dropped: Arc::new(AtomicUsize::new(0)),
            write_failed: Arc::new(AtomicBool::new(false)),
        };
        let losses = Arc::clone(&logger.dropped);
        let failed = Arc::clone(&logger.write_failed);
        thread::Builder::new().name("activity-log".into()).spawn(move || {
            let mut reported = 0;
            while let Ok(event) = incoming.recv() {
                let (result, reply) = match event {
                    Event::Line(line) => (append(&file, &line), None),
                    Event::Flush(done) => (Ok(()), Some(done)),
                };
                let result = result.and_then(|()| {
                    let total = losses.load(Ordering::Relaxed);
                    if total > reported {
                        let count = total - reported;
                        append(&file, &format!("{} WARN  [{}:logging] Dropped {count} activity events because the log queue was full.\n", timestamp(), std::process::id()))?;
                        reported = total;
                    }
                    Ok(())
                });
                if let Err(error) = result && !failed.swap(true, Ordering::Relaxed) {
                    let _ = writeln!(io::stderr().lock(), "Cannot write activity log: {error}");
                }
                if let Some(reply) = reply {
                    let _ = reply.send(!failed.load(Ordering::Relaxed));
                }
            }
        })?;
        Ok((logger, shutdown))
    }
}

impl Log for Logger {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        let target = metadata.target();
        target == "price_oxide" || target.starts_with("price_oxide::")
    }

    fn log(&self, record: &Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        // Finish overflow accounting before shutdown submits the flush.
        let state = &self.queue.state;
        if state
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |state| {
                (state < ENQUEUE_CLOSED).then(|| state + 1)
            })
            .is_err()
        {
            return;
        }
        let _reservation = Reservation(state);
        let source = record.target().split("::").last().unwrap_or("app");
        let message: String = record
            .args()
            .to_string()
            .chars()
            .take(512)
            .map(|ch| if ch.is_control() { ' ' } else { ch })
            .collect();
        let pid = std::process::id();
        let level = record.level();
        let line = format!("{} {level:<5} [{pid}:{source}] {message}\n", timestamp());
        // shortcut: Drop new events when the queue is full. Add a durable spool if loss-free logging becomes necessary.
        if let Err(TrySendError::Full(_)) = self.queue.sender.try_send(Event::Line(line)) {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn flush(&self) {}
}

pub fn init(session: Session) -> Option<Shutdown> {
    let root = crate::settings::directory()?;
    if let Err(error) = fs::create_dir_all(&root) {
        let _ = writeln!(
            io::stderr().lock(),
            "Cannot create activity log directory: {error}"
        );
        return None;
    }
    let (logger, shutdown) = match Logger::start(root.join(FILE_NAME), session) {
        Ok(writer) => writer,
        Err(error) => {
            let _ = writeln!(
                io::stderr().lock(),
                "Cannot start activity log writer: {error}"
            );
            return None;
        }
    };
    let logger = LOGGER.get_or_init(|| logger);
    log::set_logger(logger).ok()?;
    log::set_max_level(LevelFilter::Debug);
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log::error!("An unexpected Rust panic stopped a task.");
        previous(info);
    }));
    Some(shutdown)
}

#[cfg(windows)]
pub fn write_failed() -> bool {
    LOGGER
        .get()
        .is_none_or(|logger| logger.write_failed.load(Ordering::Relaxed))
}

#[cfg(windows)]
pub fn dropped_events() -> usize {
    LOGGER
        .get()
        .map_or(0, |logger| logger.dropped.load(Ordering::Relaxed))
}

#[cfg(windows)]
fn timestamp() -> String {
    use windows_sys::Win32::{Foundation::SYSTEMTIME, System::SystemInformation::GetLocalTime};
    let mut now = SYSTEMTIME::default();
    // GetLocalTime writes to this valid structure.
    unsafe { GetLocalTime(&mut now) };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        now.wYear, now.wMonth, now.wDay, now.wHour, now.wMinute, now.wSecond
    )
}

#[cfg(not(windows))]
fn timestamp() -> String {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        .to_string()
}

fn open_log_file(path: &Path) -> io::Result<fs::File> {
    OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)
}

fn claim_session(path: &Path, session: Session) -> io::Result<fs::File> {
    let log = open_log_file(path)?;
    let deadline = Instant::now() + Duration::from_millis(500);
    // Serialize the reset and lock change before any launcher can write to the log.
    loop {
        match log.try_lock() {
            Ok(()) => break,
            Err(fs::TryLockError::WouldBlock) if Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(5));
            }
            Err(error) => return Err(error.into()),
        }
    }
    let lease = open_log_file(&path.with_extension("session"))?;
    match lease.try_lock() {
        Ok(()) => {
            if session == Session::Start {
                log.set_len(0)?;
            }
            lease.unlock()?;
        }
        Err(fs::TryLockError::WouldBlock) => {}
        Err(error) => return Err(error.into()),
    }
    lease.lock_shared()?;
    Ok(lease)
}

fn append(path: &Path, line: &str) -> io::Result<()> {
    let mut file = open_log_file(path)?;
    file.lock()?;
    let len = file.metadata()?.len();
    if len + line.len() as u64 > LIMIT {
        file.seek(SeekFrom::Start(len - LIMIT / 2))?;
        let mut tail = Vec::new();
        Read::by_ref(&mut file)
            .take(LIMIT / 2)
            .read_to_end(&mut tail)?;
        let start = tail.iter().position(|&byte| byte == b'\n');
        file.rewind()?;
        if let Some(start) = start {
            file.write_all(&tail[start + 1..])?;
        }
        let end = file.stream_position()?;
        file.set_len(end)?;
    } else {
        file.seek(SeekFrom::End(0))?;
    }
    file.write_all(line.as_bytes())
}

#[cfg(any(windows, test))]
pub fn recent(path: &Path) -> io::Result<Vec<String>> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    file.lock_shared()?;
    if file.metadata()?.len() > LIMIT {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Activity log exceeds its size limit",
        ));
    }
    let mut bytes = Vec::new();
    file.take(LIMIT).read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes)
        .split_terminator('\n')
        .rev()
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_reports_missing_unreadable_and_newest_first() {
        let file = std::env::temp_dir().join(format!("oxide-recent-{}.log", std::process::id()));
        assert!(recent(&file).unwrap().is_empty());
        append(&file, "Older event\n").unwrap();
        append(&file, "New event\n").unwrap();
        assert_eq!(recent(&file).unwrap(), ["New event", "Older event"]);
        let locked = OpenOptions::new().write(true).open(&file).unwrap();
        locked.set_len(LIMIT + 1).unwrap();
        drop(locked);
        assert_eq!(
            recent(&file).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        fs::remove_file(file).unwrap();
    }

    #[test]
    fn overlapping_launches_preserve_entries_before_any_window_exists() {
        let file = std::env::temp_dir().join(format!("oxide-fresh-{}.log", std::process::id()));
        append(&file, "Previous session\n").unwrap();
        let first = claim_session(&file, Session::Start).unwrap();
        append(&file, "First launch\n").unwrap();
        let second = claim_session(&file, Session::Start).unwrap();
        assert_eq!(recent(&file).unwrap(), ["First launch"]);

        let overlay = claim_session(&file, Session::Join).unwrap();
        drop((first, second));
        let reopened = claim_session(&file, Session::Start).unwrap();
        assert_eq!(recent(&file).unwrap(), ["First launch"]);

        drop((overlay, reopened));
        let next = claim_session(&file, Session::Start).unwrap();
        assert!(recent(&file).unwrap().is_empty());
        drop(next);
        fs::remove_file(file.with_extension("session")).unwrap();
        fs::remove_file(file).unwrap();
    }

    #[test]
    fn logging_does_not_wait_for_another_file_handle() {
        let file = std::env::temp_dir().join(format!("oxide-locked-{}.log", std::process::id()));
        append(&file, "Earlier event\n").unwrap();
        let locked = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&file)
            .unwrap();
        locked.lock().unwrap();
        let (logger, shutdown) = Logger::start(file.clone(), Session::None).unwrap();
        let (sent, observed) = mpsc::channel();
        let producer = thread::spawn(move || {
            for _ in 0..=QUEUE_CAPACITY * 2 {
                logger.log(
                    &Record::builder()
                        .target("price_oxide")
                        .args(format_args!("Queued event"))
                        .build(),
                );
            }
            sent.send(logger.dropped.load(Ordering::Relaxed)).unwrap();
        });
        let dropped = observed.recv_timeout(Duration::from_secs(2));
        drop(locked);
        producer.join().unwrap();
        assert!(dropped.unwrap() > 0);
        let (done, flushed) = mpsc::sync_channel(1);
        shutdown.queue.sender.send(Event::Flush(done)).unwrap();
        assert!(flushed.recv_timeout(Duration::from_secs(5)).unwrap());
        drop(shutdown);
        let contents = fs::read_to_string(&file).unwrap();
        fs::remove_file(file).unwrap();
        assert!(contents.contains("Queued event"));
        assert!(contents.contains("activity events because the log queue was full"));
    }

    #[test]
    fn paused_producer_does_not_block_logging_or_shutdown() {
        let file =
            std::env::temp_dir().join(format!("oxide-paused-producer-{}.log", std::process::id()));
        let (logger, shutdown) = Logger::start(file.clone(), Session::None).unwrap();
        let queue = Arc::clone(&logger.queue);
        queue.state.fetch_add(1, Ordering::AcqRel);
        let (sent, observed) = mpsc::channel();
        let producer = thread::spawn(move || {
            logger.log(
                &Record::builder()
                    .target("price_oxide")
                    .args(format_args!("Other producer"))
                    .build(),
            );
            sent.send(()).unwrap();
        });
        let sent = observed.recv_timeout(Duration::from_secs(2));
        let (result, observed) = mpsc::channel();
        let closer = thread::spawn(move || {
            result.send(shutdown.flush_pending()).unwrap();
            shutdown
        });
        let flushed = observed.recv_timeout(Duration::from_secs(2));
        queue.state.fetch_sub(1, Ordering::AcqRel);
        producer.join().unwrap();
        let shutdown = closer.join().unwrap();
        sent.unwrap();
        assert!(!flushed.unwrap());
        assert!(shutdown.flush_pending());
        drop(shutdown);
        let entries = recent(&file).unwrap();
        fs::remove_file(file).unwrap();
        assert!(entries[0].contains("Other producer"));
    }

    #[test]
    fn shutdown_flushes_a_reserved_record_and_rejects_late_records() {
        struct PausedFormat(mpsc::Sender<()>, mpsc::Receiver<()>);
        impl std::fmt::Display for PausedFormat {
            fn fmt(&self, output: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                self.0.send(()).unwrap();
                self.1.recv_timeout(Duration::from_secs(3)).unwrap();
                output.write_str("Reserved record")
            }
        }

        let file =
            std::env::temp_dir().join(format!("oxide-close-race-{}.log", std::process::id()));
        let (logger, shutdown) = Logger::start(file.clone(), Session::None).unwrap();
        let logger = Arc::new(logger);
        let reserved_logger = Arc::clone(&logger);
        let (entered, reserved) = mpsc::channel();
        let (resume, paused) = mpsc::channel();
        let producer = thread::spawn(move || {
            let message = PausedFormat(entered, paused);
            reserved_logger.log(
                &Record::builder()
                    .target("price_oxide")
                    .args(format_args!("{message}"))
                    .build(),
            );
        });
        reserved.recv_timeout(Duration::from_secs(3)).unwrap();
        let (done, flushed) = mpsc::channel();
        let closer = thread::spawn(move || {
            done.send(shutdown.flush_until(Instant::now() + Duration::from_secs(3)))
                .unwrap();
            shutdown
        });
        let deadline = Instant::now() + Duration::from_secs(2);
        while logger.queue.state.load(Ordering::Acquire) < ENQUEUE_CLOSED {
            assert!(
                Instant::now() < deadline,
                "Shutdown did not close the queue"
            );
            thread::yield_now();
        }
        assert_eq!(
            logger.queue.state.load(Ordering::Acquire),
            ENQUEUE_CLOSED + 1
        );
        logger.log(
            &Record::builder()
                .target("price_oxide")
                .args(format_args!("Late record"))
                .build(),
        );
        assert!(matches!(flushed.try_recv(), Err(mpsc::TryRecvError::Empty)));
        resume.send(()).unwrap();
        assert!(flushed.recv_timeout(Duration::from_secs(3)).unwrap());
        let entries = recent(&file).unwrap();
        producer.join().unwrap();
        drop(closer.join().unwrap());
        fs::remove_file(file).unwrap();
        assert_eq!(entries.len(), 1);
        assert!(entries[0].ends_with("Reserved record"));
    }

    #[test]
    fn shutdown_saves_pending_drop_summary_without_another_line() {
        let file =
            std::env::temp_dir().join(format!("oxide-pending-drops-{}.log", std::process::id()));
        let (logger, shutdown) = Logger::start(file.clone(), Session::None).unwrap();
        logger.dropped.store(3, Ordering::Relaxed);
        assert!(shutdown.flush_pending());
        assert_eq!(logger.dropped.load(Ordering::Relaxed), 3);
        drop(shutdown);
        let lines = recent(&file).unwrap();
        fs::remove_file(file).unwrap();
        assert_eq!(lines.len(), 1);
        assert!(lines[0].contains("Dropped 3 activity events because the log queue was full."));
    }

    #[test]
    fn shutdown_reports_failed_append() {
        let parent =
            std::env::temp_dir().join(format!("oxide-blocked-parent-{}", std::process::id()));
        fs::write(&parent, b"Not a directory").unwrap();
        let (logger, shutdown) = Logger::start(parent.join(FILE_NAME), Session::None).unwrap();
        logger
            .queue
            .sender
            .send(Event::Line("Unsaved event\n".into()))
            .unwrap();
        logger.dropped.store(3, Ordering::Relaxed);
        assert!(!shutdown.flush_pending());
        assert!(logger.write_failed.load(Ordering::Relaxed));
        fs::remove_file(parent).unwrap();
    }

    #[test]
    fn shutdown_times_out_if_log_stays_locked() {
        let file = std::env::temp_dir().join(format!("oxide-shutdown-{}.log", std::process::id()));
        append(&file, "Earlier event\n").unwrap();
        let locked = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&file)
            .unwrap();
        locked.lock().unwrap();
        let (logger, shutdown) = Logger::start(file.clone(), Session::None).unwrap();
        logger
            .queue
            .sender
            .send(Event::Line("Pending event\n".into()))
            .unwrap();
        let (result, observed) = mpsc::channel();
        let closer = thread::spawn(move || {
            result.send(shutdown.flush_pending()).unwrap();
        });
        let outcome = observed.recv_timeout(Duration::from_secs(2));
        drop(locked);
        closer.join().unwrap();
        assert!(!outcome.unwrap());
        assert_eq!(recent(&file).unwrap()[0], "Pending event");
        fs::remove_file(file).unwrap();
    }

    #[test]
    fn concurrent_writers_keep_complete_recent_lines_within_limit() {
        let file = std::env::temp_dir().join(format!("oxide-activity-{}.log", std::process::id()));
        let write = |label: char| {
            let line = format!("{}\n", label.to_string().repeat(1000));
            for _ in 0..200 {
                append(&file, &line).unwrap();
            }
        };
        std::thread::scope(|scope| {
            scope.spawn(|| write('a'));
            write('b');
        });
        let contents = fs::read_to_string(&file).unwrap();
        fs::remove_file(&file).unwrap();
        assert!(contents.len() as u64 <= LIMIT);
        assert!(contents.ends_with('\n'));
        assert!(contents.lines().count() >= 120);
        assert!(contents.lines().all(|line| {
            line.len() == 1000 && line.bytes().all(|byte| byte == line.as_bytes()[0])
        }));
    }
}
