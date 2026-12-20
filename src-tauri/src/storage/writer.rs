//! Process-local FIFO admission for every write to the same SQLite main file.
//! SQLite still owns atomicity, WAL visibility and inter-process locking.
//! Format and write boundaries follow .agents/decisions.md.

use super::{ContractError, ErrorCode, Result};
use rusqlite::{Connection, Transaction, TransactionBehavior};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet, VecDeque},
    marker::PhantomData,
    ops::Deref,
    rc::Rc,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Condvar, LazyLock, Mutex, MutexGuard, Weak,
    },
    thread::ThreadId,
    time::Duration,
};

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
enum Identity {
    #[cfg(windows)]
    File {
        volume: u64,
        id: [u8; 16],
    },
    #[cfg(unix)]
    File {
        device: u64,
        inode: u64,
    },
    Private(usize),
}

fn connection_id(conn: &Connection) -> usize {
    // Only used as an identity while the caller owns this connection. Never
    // dereferenced or used after close, and never compared across processes.
    unsafe { conn.handle() as usize }
}

fn identity(conn: &Connection) -> Result<Identity> {
    if conn.path().map_or(true, str::is_empty) {
        // Production uses private memory/temp connections, never shared-cache
        // memory URIs. They do not own a shared on-disk main file.
        return Ok(Identity::Private(connection_id(conn)));
    }
    file_identity(conn)
}

#[cfg(windows)]
fn file_identity(conn: &Connection) -> Result<Identity> {
    use rusqlite::ffi;
    use windows::Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{FileIdInfo, GetFileInformationByHandleEx, FILE_ID_INFO},
    };
    let mut handle = HANDLE::default();
    // The bundled Windows VFS writes its *already open* HANDLE into this slot.
    // Do not reopen a path: case, symlinks, hardlinks and replacement files must
    // be identified by the file actually held by SQLite. SQLite owns the handle.
    let code = unsafe {
        ffi::sqlite3_file_control(
            conn.handle(),
            c"main".as_ptr(),
            ffi::SQLITE_FCNTL_WIN32_GET_HANDLE,
            (&mut handle as *mut HANDLE).cast(),
        )
    };
    if code != ffi::SQLITE_OK {
        return Err(ContractError::new(
            ErrorCode::Db,
            format!("SQLite 文件身份不可用（{code}），未开始写入"),
        ));
    }
    let mut info = FILE_ID_INFO::default();
    unsafe {
        GetFileInformationByHandleEx(
            handle,
            FileIdInfo,
            (&mut info as *mut FILE_ID_INFO).cast(),
            std::mem::size_of::<FILE_ID_INFO>() as u32,
        )
    }
    .map_err(|error| {
        ContractError::new(ErrorCode::Db, format!("无法读取数据库文件身份：{error}"))
    })?;
    Ok(Identity::File {
        volume: info.VolumeSerialNumber,
        id: info.FileId.Identifier,
    })
}

#[cfg(unix)]
fn file_identity(conn: &Connection) -> Result<Identity> {
    // Development/test fallback only; the Windows product uses its live HANDLE.
    use std::os::unix::fs::MetadataExt;
    let metadata = std::fs::metadata(conn.path().unwrap_or_default())
        .map_err(|error| ContractError::new(ErrorCode::Db, error.to_string()))?;
    Ok(Identity::File {
        device: metadata.dev(),
        inode: metadata.ino(),
    })
}

#[cfg(not(any(windows, unix)))]
fn file_identity(_conn: &Connection) -> Result<Identity> {
    Err(ContractError::new(
        ErrorCode::Db,
        "此平台不支持数据库文件身份",
    ))
}

#[derive(Default)]
struct Registry {
    gates: HashMap<Identity, Weak<Gate>>,
    // Only an actual failed rollback may enter this set. Keeping that file
    // failed closed until process restart is deliberate: &Connection cannot
    // safely close a still-borrowed connection or prove another owner closed it.
    failed: HashSet<Identity>,
}
static REGISTRY: LazyLock<Mutex<Registry>> = LazyLock::new(Mutex::default);

#[derive(Default)]
struct Gate {
    state: Mutex<State>,
    changed: Condvar,
}
#[derive(Default)]
struct State {
    owner: Option<Owner>,
    queue: VecDeque<u64>,
    next: u64,
    failed: bool,
}
struct Owner {
    thread: ThreadId,
    connection: usize,
    depth: usize,
}

// No user/SQLite code runs with these mutexes held. An unwind cannot partially
// commit database state here; preserve the queue instead of resetting tickets.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}
fn failed() -> ContractError {
    ContractError::new(ErrorCode::Db, "数据库写入恢复失败，请重启应用后重试")
}
fn failed_after_rollback(error: impl std::fmt::Display) -> ContractError {
    ContractError::new(
        ErrorCode::Db,
        format!("数据库事务恢复失败（回滚失败：{error}），请重启应用后重试"),
    )
}
fn gate(key: &Identity) -> Result<Arc<Gate>> {
    let mut registry = lock(&REGISTRY);
    registry.gates.retain(|_, value| value.strong_count() != 0);
    if registry.failed.contains(key) {
        return Err(failed());
    }
    if let Some(gate) = registry.gates.get(key).and_then(Weak::upgrade) {
        return Ok(gate);
    }
    let gate = Arc::new(Gate::default());
    registry.gates.insert(key.clone(), Arc::downgrade(&gate));
    Ok(gate)
}

fn fail_closed(identity: &Identity, gate: &Gate) {
    lock(&REGISTRY).failed.insert(identity.clone());
    lock(&gate.state).failed = true;
    gate.changed.notify_all();
    log::error!("SQLite writer recovery failed; this file stays closed until restart");
}

thread_local! {
    static CANCELLATION: RefCell<Option<Arc<AtomicBool>>> = const { RefCell::new(None) };
}
#[cfg(test)]
struct CancellationScope(Option<Arc<AtomicBool>>);
#[cfg(test)]
impl Drop for CancellationScope {
    fn drop(&mut self) {
        CANCELLATION.with(|slot| *slot.borrow_mut() = self.0.take());
    }
}

/// Scope the existing recovery stop flag to its synchronous blocking worker.
/// It is checked before each admission, not after partially applying a write.
#[cfg(test)]
pub fn with_write_cancellation<T>(stop: Arc<AtomicBool>, work: impl FnOnce() -> T) -> T {
    let previous = CANCELLATION.with(|slot| slot.replace(Some(stop)));
    let _scope = CancellationScope(previous);
    work()
}

fn cancelled(stop: &Option<Arc<AtomicBool>>) -> bool {
    stop.as_ref()
        .is_some_and(|stop| stop.load(Ordering::Acquire))
}
fn cancel_error() -> ContractError {
    ContractError::new(ErrorCode::Db, "同步已停止")
}
fn busy() -> ContractError {
    rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY), None)
        .into()
}

/// A synchronous SQL scope, including implicit writes. Reentrant only on the
/// same connection and thread. It never opens a transaction or changes timeout.
#[must_use]
pub struct WriterGuard {
    identity: Identity,
    gate: Arc<Gate>,
    // SQLite transactions/connection borrows cannot migrate between threads.
    _thread: PhantomData<Rc<()>>,
}

/// Stable pointer to the already-admitted file gate. Savepoint recovery uses
/// this instead of re-identifying the file after a failed recovery command.
#[derive(Clone)]
pub(super) struct RecoveryToken {
    identity: Identity,
    gate: Arc<Gate>,
}

impl RecoveryToken {
    pub(super) fn fail_closed(&self) {
        fail_closed(&self.identity, &self.gate);
    }
}

impl WriterGuard {
    pub(super) fn recovery_token(&self) -> RecoveryToken {
        RecoveryToken {
            identity: self.identity.clone(),
            gate: self.gate.clone(),
        }
    }
}

impl Drop for WriterGuard {
    fn drop(&mut self) {
        let mut state = lock(&self.gate.state);
        if let Some(owner) = state.owner.as_mut() {
            owner.depth -= 1;
            if owner.depth == 0 {
                state.owner = None;
                self.gate.changed.notify_all();
            }
        }
    }
}

struct Waiting {
    gate: Arc<Gate>,
    ticket: u64,
}
impl Drop for Waiting {
    fn drop(&mut self) {
        let mut state = lock(&self.gate.state);
        state.queue.retain(|ticket| *ticket != self.ticket);
        self.gate.changed.notify_all();
    }
}

fn acquire(conn: &Connection, key: &Identity, wait: bool) -> Result<WriterGuard> {
    let gate = gate(key)?;
    let stop = CANCELLATION.with(|slot| slot.borrow().clone());
    let thread = std::thread::current().id();
    let connection = connection_id(conn);
    let ticket = {
        let mut state = lock(&gate.state);
        if state.failed {
            return Err(failed());
        }
        if let Some(owner) = state.owner.as_mut() {
            if owner.thread == thread {
                if owner.connection != connection {
                    if !wait {
                        return Err(busy());
                    }
                    return Err(ContractError::new(
                        ErrorCode::Db,
                        "同一线程不能在持有数据库写入时通过另一连接再次写入",
                    ));
                }
                // Existing outer atomic work must finish even if stop arrived.
                owner.depth += 1;
                return Ok(WriterGuard {
                    identity: key.clone(),
                    gate: gate.clone(),
                    _thread: PhantomData,
                });
            }
        }
        if cancelled(&stop) {
            return Err(cancel_error());
        }
        if state.owner.is_none() && state.queue.is_empty() {
            state.owner = Some(Owner {
                thread,
                connection,
                depth: 1,
            });
            return Ok(WriterGuard {
                identity: key.clone(),
                gate: gate.clone(),
                _thread: PhantomData,
            });
        }
        if !wait {
            return Err(busy());
        }
        let ticket = state.next;
        state.next = state
            .next
            .checked_add(1)
            .ok_or_else(|| ContractError::new(ErrorCode::Internal, "数据库写入排队序号已耗尽"))?;
        state.queue.push_back(ticket);
        ticket
    };
    // The waiter owns its queue entry. Cancellation/unwind withdraws only that
    // entry; the next caller can never strand a missing head ticket.
    let _waiting = Waiting {
        gate: gate.clone(),
        ticket,
    };
    let mut state = lock(&gate.state);
    loop {
        if state.failed {
            return Err(failed());
        }
        if cancelled(&stop) {
            return Err(cancel_error());
        }
        if state.owner.is_none() && state.queue.front() == Some(&ticket) {
            state.queue.pop_front();
            state.owner = Some(Owner {
                thread,
                connection,
                depth: 1,
            });
            return Ok(WriterGuard {
                identity: key.clone(),
                gate: gate.clone(),
                _thread: PhantomData,
            });
        }
        state = if stop.is_some() {
            // Cancellation polling, not a recovery cadence or a fairness sleep.
            gate.changed
                .wait_timeout(state, Duration::from_millis(25))
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0
        } else {
            gate.changed
                .wait(state)
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        };
    }
}

pub fn writer_guard(conn: &Connection) -> Result<WriterGuard> {
    acquire(conn, &identity(conn)?, true)
}

/// The field/drop order is intentional: finish SQLite rollback before releasing
/// admission. Deref preserves helpers that explicitly accept &Transaction.
#[must_use]
pub struct WriteTransaction<'conn> {
    transaction: Option<Transaction<'conn>>,
    permit: WriterGuard,
    conn: &'conn Connection,
    identity: Identity,
}
impl<'conn> Deref for WriteTransaction<'conn> {
    type Target = Transaction<'conn>;
    fn deref(&self) -> &Self::Target {
        self.transaction.as_ref().expect("live write transaction")
    }
}
impl WriteTransaction<'_> {
    fn require_closed(&self) {
        if !self.conn.is_autocommit() {
            // No silent permit release after a rollback failure. Every waiting
            // or future writer gets a recovery error instead of a hung ticket.
            fail_closed(&self.identity, &self.permit.gate);
        }
    }
    pub fn commit(mut self) -> Result<()> {
        let transaction = self.transaction.take().expect("live write transaction");
        if lock(&self.permit.gate.state).failed {
            return match transaction.rollback() {
                Ok(()) => Err(failed()),
                Err(error) => {
                    log::error!(
                        "SQLite outer rollback failed after SAVEPOINT recovery failure: {error}"
                    );
                    fail_closed(&self.identity, &self.permit.gate);
                    Err(failed_after_rollback(error))
                }
            };
        }
        let result = transaction.commit().map_err(ContractError::from);
        // rusqlite's consumed Transaction also attempts rollback on COMMIT error.
        self.require_closed();
        result
    }
}
impl Drop for WriteTransaction<'_> {
    fn drop(&mut self) {
        if let Some(transaction) = self.transaction.take() {
            if self.conn.is_autocommit() {
                // SQLite can already have rolled back a transaction after an
                // error. Its default Drop recognizes that terminal state.
                drop(transaction);
            } else if let Err(error) = transaction.rollback() {
                log::error!("SQLite writer rollback failed: {error}");
            }
            self.require_closed();
        }
        // `permit` drops only after this method and SQLite rollback have ended.
    }
}

fn transaction(conn: &Connection, wait: bool) -> Result<WriteTransaction<'_>> {
    if !conn.is_autocommit() {
        return Err(ContractError::new(
            ErrorCode::Db,
            "cannot start a transaction within a transaction",
        ));
    }
    let identity = identity(conn)?;
    let permit = acquire(conn, &identity, wait)?;
    let transaction = match Transaction::new_unchecked(conn, TransactionBehavior::Immediate) {
        Ok(transaction) => transaction,
        Err(error) => {
            // A failed BEGIN normally remains autocommit. If SQLite reports an
            // active transaction despite the error, close it before admission
            // is released, or keep this actual file failed closed.
            if !conn.is_autocommit() {
                if let Err(rollback) = conn.execute_batch("ROLLBACK") {
                    log::error!("SQLite failed-BEGIN rollback failed: {rollback}");
                }
                if !conn.is_autocommit() {
                    fail_closed(&identity, &permit.gate);
                }
            }
            return Err(error.into());
        }
    };
    Ok(WriteTransaction {
        transaction: Some(transaction),
        permit,
        conn,
        identity,
    })
}

pub fn write_transaction(conn: &Connection) -> Result<WriteTransaction<'_>> {
    transaction(conn, true)
}

/// Maintenance preserves its existing busy=skip policy and cannot jump a waiter.
pub fn try_write_transaction(conn: &Connection) -> Result<WriteTransaction<'_>> {
    transaction(conn, false)
}

struct SavepointGuard<'a> {
    conn: &'a Connection,
    name: &'a str,
    recovery: RecoveryToken,
    active: bool,
}

impl<'a> SavepointGuard<'a> {
    fn begin(
        conn: &'a Connection,
        name: &'a str,
        recovery: RecoveryToken,
    ) -> rusqlite::Result<Self> {
        conn.execute_batch(&format!("SAVEPOINT {name}"))?;
        Ok(Self {
            conn,
            name,
            recovery,
            active: true,
        })
    }

    fn release(mut self) -> Result<()> {
        self.active = false;
        match self.conn.execute_batch(&format!("RELEASE {}", self.name)) {
            Ok(()) => Ok(()),
            Err(error) => {
                self.recovery.fail_closed();
                Err(ContractError::new(ErrorCode::Db,
                    format!(
                        "savepoint {} RELEASE 失败，当前数据库连接已故障关闭，请重启应用后重试: {error}",
                        self.name
                    ),
                ))
            }
        }
    }

    fn rollback(mut self) -> Result<()> {
        self.active = false;
        match self.conn.execute_batch(&format!(
            "ROLLBACK TO {name}; RELEASE {name}",
            name = self.name
        )) {
            Ok(()) => Ok(()),
            Err(error) => {
                self.recovery.fail_closed();
                Err(ContractError::new(ErrorCode::Db,
                    format!(
                        "savepoint {} ROLLBACK TO/RELEASE 失败，当前数据库连接已故障关闭，请重启应用后重试: {error}",
                        self.name
                    ),
                ))
            }
        }
    }
}

impl Drop for SavepointGuard<'_> {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        self.active = false;
        if let Err(error) = self.conn.execute_batch(&format!(
            "ROLLBACK TO {name}; RELEASE {name}",
            name = self.name
        )) {
            self.recovery.fail_closed();
            log::error!(
                "savepoint {} RAII rollback failed during unwinding: {error}",
                self.name
            );
        }
    }
}

fn preserve_business_error(mut original: ContractError, recovery: ContractError) -> ContractError {
    let original_message = std::mem::take(&mut original.message);
    original.message = format!(
        "{}；内层 savepoint 回滚失败，数据库连接已故障关闭：{recovery}",
        original_message
    );
    original
}

/// 复合写的原子性守卫（R3 内容重指/条目创建的故障原子性）：把「新 contents 行
/// 写入 + 条目重指/回填 + 旧行回收」包成可嵌套的 SAVEPOINT——`f` 内任一语句
/// 失败即整体回滚，「新行已建但条目 UPDATE 失败」的孤儿窗口与「条目已插但
/// content_id 未回填」的半提交态在事务层不存在。
///
/// 为什么用 SAVEPOINT 而不是 `Connection::transaction`：本函数被 sync 入库
/// （staged/文件夹路径在调用方已有事务内以 `&Transaction` 调用）与命令层
/// （autocommit）共用；SAVEPOINT 在两种上下文中都可安全嵌套。autocommit 下
/// RELEASE 即提交，进程崩溃由 WAL 恢复丢弃未提交写。名称由调用方按站点给固定
/// 字面量（无外部输入进 SQL）。
pub fn with_write_savepoint<T>(
    conn: &Connection,
    name: &str,
    f: impl FnOnce() -> Result<T>,
) -> Result<T> {
    let writer = writer_guard(conn)?;
    let recovery = writer.recovery_token();
    // Standalone callers need a write reservation before the savepoint reads.
    // Nested callers already own their outer write transaction; preserve the
    // savepoint rollback boundary rather than opening a nested BEGIN.
    let outer = if conn.is_autocommit() {
        Some(write_transaction(conn)?)
    } else {
        None
    };
    let savepoint = SavepointGuard::begin(conn, name, recovery)?;
    match f() {
        Ok(value) => {
            savepoint.release()?;
            if let Some(outer) = outer {
                outer.commit()?;
            }
            Ok(value)
        }
        Err(err) => {
            if let Err(rb) = savepoint.rollback() {
                return Err(preserve_business_error(err, rb));
            }
            Err(err)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        path::{Path, PathBuf},
        sync::{atomic::AtomicU64, mpsc},
        time::Instant,
    };

    static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

    struct TestDb(PathBuf);
    impl TestDb {
        fn new() -> Self {
            let root = std::env::var_os("FLUXREADER_TEST_ROOT")
                .map(PathBuf::from)
                .unwrap_or_else(std::env::temp_dir);
            let dir = root.join(format!(
                "fluxreader-storage-writer-{}-{}",
                std::process::id(),
                NEXT_DIR.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
        fn path(&self) -> PathBuf {
            self.0.join("main.db")
        }
        fn open(&self) -> Connection {
            open_raw(&self.path())
        }
    }
    impl Drop for TestDb {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn open_raw(path: &Path) -> Connection {
        let conn = Connection::open(path).unwrap();
        conn.busy_timeout(Duration::ZERO).unwrap();
        conn.pragma_update(None, "journal_mode", "WAL").unwrap();
        conn.pragma_update(None, "foreign_keys", true).unwrap();
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS writes(seq INTEGER PRIMARY KEY,actor TEXT NOT NULL);",
        )
        .unwrap();
        conn
    }

    fn wait_for_queue(gate: &Gate, count: usize) {
        let start = Instant::now();
        loop {
            if lock(&gate.state).queue.len() == count {
                return;
            }
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "writer did not reach queue"
            );
            std::thread::yield_now();
        }
    }

    fn actors(conn: &Connection) -> Vec<String> {
        conn.prepare("SELECT actor FROM writes ORDER BY seq")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .map(std::result::Result::unwrap)
            .collect()
    }

    #[test]
    fn writer_fifo_two_connections_prevents_recovery_reacquiring_ahead_of_foreground() {
        let dir = TestDb::new();
        let foreground = dir.open();
        let recovery = dir.open();
        let gate = gate(&identity(&foreground).unwrap()).unwrap();
        let (held_tx, held_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let recovery_thread = std::thread::spawn(move || {
            let tx = write_transaction(&recovery).unwrap();
            tx.execute("INSERT INTO writes(actor) VALUES('recovery-first')", [])
                .unwrap();
            held_tx.send(()).unwrap();
            release_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            tx.commit().unwrap();
            for _ in 0..32 {
                let tx = write_transaction(&recovery).unwrap();
                tx.execute("INSERT INTO writes(actor) VALUES('recovery-next')", [])
                    .unwrap();
                tx.commit().unwrap();
            }
        });
        held_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let foreground_thread = std::thread::spawn(move || {
            let tx = write_transaction(&foreground).unwrap();
            tx.execute("INSERT INTO writes(actor) VALUES('foreground')", [])
                .unwrap();
            tx.commit().unwrap();
            foreground
        });
        wait_for_queue(&gate, 1);
        release_tx.send(()).unwrap();
        let foreground = foreground_thread.join().unwrap();
        recovery_thread.join().unwrap();
        let order = actors(&foreground);
        assert_eq!(&order[..2], &["recovery-first", "foreground"]);
        assert_eq!(order.len(), 34);
    }

    #[test]
    fn writer_rollback_and_commit_failure_release_only_after_sqlite_is_closed() {
        let dir = TestDb::new();
        let first = dir.open();
        let second = dir.open();
        first.execute_batch("CREATE TABLE parent(id INTEGER PRIMARY KEY); CREATE TABLE child(parent INTEGER REFERENCES parent(id) DEFERRABLE INITIALLY DEFERRED);").unwrap();
        {
            let tx = write_transaction(&first).unwrap();
            tx.execute("INSERT INTO writes(actor) VALUES('rolled-back')", [])
                .unwrap();
        }
        assert!(first.is_autocommit());
        assert!(actors(&second).is_empty());
        let tx = write_transaction(&first).unwrap();
        tx.execute("INSERT INTO child(parent) VALUES(404)", [])
            .unwrap();
        assert!(tx.commit().is_err());
        assert!(first.is_autocommit());
        let tx = write_transaction(&second).unwrap();
        tx.execute("INSERT INTO writes(actor) VALUES('after-error')", [])
            .unwrap();
        tx.commit().unwrap();
        assert_eq!(actors(&first), ["after-error"]);
    }

    #[test]
    fn writer_unwind_rolls_back_before_allowing_the_next_connection() {
        let dir = TestDb::new();
        let first = dir.open();
        let second = dir.open();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let tx = write_transaction(&first).unwrap();
            tx.execute("INSERT INTO writes(actor) VALUES('panic')", [])
                .unwrap();
            panic!("injected writer unwind");
        }));
        assert!(result.is_err());
        assert!(first.is_autocommit());
        let tx = write_transaction(&second).unwrap();
        tx.execute("INSERT INTO writes(actor) VALUES('after-unwind')", [])
            .unwrap();
        tx.commit().unwrap();
        assert_eq!(actors(&first), ["after-unwind"]);
    }

    #[test]
    fn writer_nested_savepoint_keeps_outer_atomicity_and_handles_panic_unwind() {
        let dir = TestDb::new();
        let first = dir.open();
        let second = dir.open();
        let tx = write_transaction(&first).unwrap();
        tx.execute("INSERT INTO writes(actor) VALUES('outer')", [])
            .unwrap();
        let nested = with_write_savepoint(&tx, "writer_nested", || {
            let _guard = writer_guard(&tx)?;
            tx.execute("INSERT INTO writes(actor) VALUES('inner')", [])?;
            Err::<(), _>(ContractError::new(ErrorCode::Validate, "rollback inner"))
        });
        assert_eq!(nested.unwrap_err().code, ErrorCode::Validate);
        assert!(write_transaction(&first).is_err());

        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            with_write_savepoint(&tx, "writer_panic", || -> Result<()> {
                tx.execute("INSERT INTO writes(actor) VALUES('inner-panic')", [])?;
                panic!("injected nested savepoint panic");
            })
        }));
        assert!(panicked.is_err());
        assert_eq!(actors(&tx), ["outer"]);
        assert!(!first.is_autocommit());
        tx.execute("INSERT INTO writes(actor) VALUES('after-panic')", [])
            .unwrap();
        tx.commit().unwrap();
        assert_eq!(actors(&second), ["outer", "after-panic"]);
    }

    #[test]
    fn writer_cancelled_waiter_withdraws_ticket_without_losing_later_writes() {
        let dir = TestDb::new();
        let first = dir.open();
        let second = dir.open();
        let third = dir.open();
        let gate = gate(&identity(&first).unwrap()).unwrap();
        let tx = write_transaction(&first).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_clone = Arc::clone(&stop);
        let cancelled_thread = std::thread::spawn(move || {
            with_write_cancellation(stop_clone, || write_transaction(&second).map(|_| ()))
        });
        wait_for_queue(&gate, 1);
        stop.store(true, Ordering::Release);
        assert!(cancelled_thread.join().unwrap().is_err());
        tx.commit().unwrap();
        let tx3 = write_transaction(&third).unwrap();
        tx3.execute("INSERT INTO writes(actor) VALUES('third')", [])
            .unwrap();
        tx3.commit().unwrap();
        assert_eq!(actors(&first), ["third"]);
    }
}
