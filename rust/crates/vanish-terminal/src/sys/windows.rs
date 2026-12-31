//! The Win32 calls that have no safe wrapper: job objects, pseudo consoles and the process
//! table. This is the only module of the crate with `unsafe` code.
//!
//! SAFETY, for every block below: each handle is owned by an `OwnedHandle` (or closed by its
//! one owner) and outlives the call that borrows it, every pointer points at a live local of the
//! size passed with it, and wide strings are NUL terminated by `wide` and `environment_block`.
#![allow(unsafe_code)]

use std::ffi::{OsStr, c_void};
use std::fs::File;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::ptr::{null, null_mut};
use std::sync::{Mutex, Once, PoisonError};
use std::time::Instant;

use windows_sys::Win32::Foundation::{
    ERROR_NO_MORE_FILES, FILETIME, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
};
use windows_sys::Win32::System::Console::{
    COORD, ClosePseudoConsole, CreatePseudoConsole, HPCON, ResizePseudoConsole,
    SetConsoleCtrlHandler,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, IsProcessInJob, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOBOBJECT_BASIC_PROCESS_ID_LIST, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectBasicProcessIdList, JobObjectExtendedLimitInformation, QueryInformationJobObject,
    SetInformationJobObject, TerminateJobObject,
};
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::Threading::{
    CREATE_UNICODE_ENVIRONMENT, CreateProcessW, DeleteProcThreadAttributeList,
    EXTENDED_STARTUPINFO_PRESENT, GetExitCodeProcess, GetProcessTimes, INFINITE,
    InitializeProcThreadAttributeList, OpenProcess, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE,
    PROCESS_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA, PROCESS_SYNCHRONIZE,
    PROCESS_TERMINATE, STARTF_USESTDHANDLES, STARTUPINFOEXW, TerminateProcess,
    UpdateProcThreadAttribute, WaitForSingleObject,
};

fn check(ok: i32) -> io::Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn owned(handle: HANDLE) -> io::Result<OwnedHandle> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a fresh, valid handle that nothing else owns.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle as RawHandle) })
}

fn raw(handle: &OwnedHandle) -> HANDLE {
    handle.as_raw_handle() as HANDLE
}

/// A job object: every process started in it, and what those start, can be ended together.
#[derive(Debug)]
pub(crate) struct Job(OwnedHandle);

impl Job {
    pub(crate) fn new() -> io::Result<Self> {
        // SAFETY: no attributes, no name.
        owned(unsafe { CreateJobObjectW(null(), null()) }).map(Self)
    }

    /// Whether Windows ends the processes when the last handle to the job closes, which it also
    /// does for a server that crashed.
    pub(crate) fn kill_on_close(&self, kill: bool) -> io::Result<()> {
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        if kill {
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        }
        // SAFETY: `limits` is the structure this class takes, with its size.
        check(unsafe {
            SetInformationJobObject(
                raw(&self.0),
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&limits).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        })
    }

    pub(crate) fn assign(&self, process: RawHandle) -> io::Result<()> {
        // SAFETY: see the module comment.
        check(unsafe { AssignProcessToJobObject(raw(&self.0), process as HANDLE) })
    }

    pub(crate) fn terminate(&self) -> io::Result<()> {
        // SAFETY: see the module comment.
        check(unsafe { TerminateJobObject(raw(&self.0), 1) })
    }

    fn member(&self, pid: u32, access: u32) -> io::Result<OwnedHandle> {
        let access = access | PROCESS_QUERY_LIMITED_INFORMATION;
        // SAFETY: plain call.
        let process = owned(unsafe { OpenProcess(access, 0, pid) })?;
        let mut inside = 0;
        // SAFETY: see the module comment.
        check(unsafe { IsProcessInJob(raw(&process), raw(&self.0), &mut inside) })?;
        // The id may belong to a stranger by now.
        if inside == 0 {
            return Err(io::Error::other("the process is not in the job"));
        }
        Ok(process)
    }

    /// Tokio already holds the program's handle. Keep the others before terminating the job.
    pub(crate) fn retain_others(&self, program: Option<u32>) -> io::Result<Vec<OwnedHandle>> {
        Ok(self
            .pids()?
            .into_iter()
            .filter(|pid| Some(*pid) != program)
            .filter_map(|pid| self.member(pid, PROCESS_SYNCHRONIZE).ok())
            .collect())
    }

    /// A job inside this one, for a process of this one and what it starts from now on.
    pub(crate) fn part(&self, pid: u32) -> io::Result<Self> {
        let process = self.member(pid, PROCESS_SET_QUOTA | PROCESS_TERMINATE)?;
        let part = Self::new()?;
        part.kill_on_close(true)?;
        part.assign(process.as_raw_handle())?;
        Ok(part)
    }

    /// The processes in the job now.
    pub(crate) fn pids(&self) -> io::Result<Vec<u32>> {
        let mut capacity = 64usize;
        while capacity <= 65_536 {
            // Two u32 counts, then pointer-sized process ids.
            let mut buffer = vec![0usize; 2 + capacity];
            let bytes = u32::try_from(size_of_val(buffer.as_slice())).unwrap_or(u32::MAX);
            // SAFETY: the buffer is aligned for the struct and `bytes` is its size.
            let ok = unsafe {
                QueryInformationJobObject(
                    raw(&self.0),
                    JobObjectBasicProcessIdList,
                    buffer.as_mut_ptr().cast(),
                    bytes,
                    null_mut(),
                )
            };
            // SAFETY: the buffer is at least as large as the header struct.
            let header = unsafe { &*buffer.as_ptr().cast::<JOBOBJECT_BASIC_PROCESS_ID_LIST>() };
            let assigned = header.NumberOfAssignedProcesses as usize;
            let listed = header.NumberOfProcessIdsInList as usize;
            if assigned > capacity {
                capacity = assigned;
                continue;
            }
            if ok == 0 {
                return Err(io::Error::last_os_error());
            }
            let first = std::mem::offset_of!(JOBOBJECT_BASIC_PROCESS_ID_LIST, ProcessIdList)
                / size_of::<usize>();
            return job_pids(assigned, listed, &buffer[first..]);
        }
        Err(io::Error::other("too many processes in the job"))
    }
}

fn job_pids(assigned: usize, listed: usize, entries: &[usize]) -> io::Result<Vec<u32>> {
    let incomplete = || io::Error::other("incomplete job process list");
    if assigned != listed {
        return Err(incomplete());
    }
    entries
        .get(..listed)
        .ok_or_else(incomplete)?
        .iter()
        .map(|&pid| {
            u32::try_from(pid)
                .ok()
                .filter(|pid| *pid != 0)
                .ok_or_else(incomplete)
        })
        .collect()
}

#[test]
fn an_incomplete_job_is_not_an_empty_one() {
    assert!(job_pids(1, 0, &[]).is_err());
    assert!(job_pids(2, 1, &[19]).is_err());
    assert!(job_pids(2, 2, &[19]).is_err());
    assert!(job_pids(1, 1, &[0]).is_err());
    assert_eq!(job_pids(0, 0, &[]).unwrap(), Vec::<u32>::new());
    assert_eq!(job_pids(2, 2, &[11, 12, 0]).unwrap(), vec![11, 12]);
}

fn snapshot(flags: u32) -> io::Result<OwnedHandle> {
    // SAFETY: plain call.
    owned(unsafe { CreateToolhelp32Snapshot(flags, 0) })
}

/// Every process as `(pid, parent pid, image name)`, without opening any of them.
pub(crate) fn process_table() -> io::Result<Vec<(u32, u32, String)>> {
    let snapshot = snapshot(TH32CS_SNAPPROCESS)?;
    // SAFETY: an all-zero PROCESSENTRY32W is valid; dwSize is set before use.
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
    let mut processes = Vec::new();
    // SAFETY: see the module comment.
    let mut more = unsafe { Process32FirstW(raw(&snapshot), &mut entry) };
    while more != 0 {
        if entry.th32ProcessID > 0 {
            let name = entry.szExeFile.split(|&c| c == 0).next().unwrap_or(&[]);
            processes.push((
                entry.th32ProcessID,
                entry.th32ParentProcessID,
                String::from_utf16_lossy(name),
            ));
        }
        // SAFETY: see the module comment.
        more = unsafe { Process32NextW(raw(&snapshot), &mut entry) };
    }
    let error = io::Error::last_os_error();
    if processes.is_empty()
        || error.raw_os_error().map(|code| code as u32) != Some(ERROR_NO_MORE_FILES)
    {
        return Err(error);
    }
    Ok(processes)
}

/// A process that a handle keeps from being mixed up: its id is not given again while this lives.
#[derive(Debug)]
pub(crate) struct Known {
    process: OwnedHandle,
    pid: u32,
    started: u64,
}

impl Known {
    fn open(pid: u32) -> io::Result<Self> {
        let rights = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE | PROCESS_SYNCHRONIZE;
        // SAFETY: plain call.
        let process = owned(unsafe { OpenProcess(rights, 0, pid) })?;
        let mut times = [FILETIME::default(); 4];
        let [created, exited, kernel, user] = &mut times;
        // SAFETY: see the module comment.
        check(unsafe { GetProcessTimes(raw(&process), created, exited, kernel, user) })?;
        let started = u64::from(created.dwHighDateTime) << 32 | u64::from(created.dwLowDateTime);
        Ok(Self {
            process,
            pid,
            started,
        })
    }

    fn is_gone(&self) -> bool {
        // SAFETY: see the module comment.
        unsafe { WaitForSingleObject(raw(&self.process), 0) == WAIT_OBJECT_0 }
    }
}

/// TerminateJobObject requests termination. Only the individual process handles signal exit.
pub(crate) fn wait_for_exit(members: Vec<OwnedHandle>, early: Vec<Known>, deadline: Instant) {
    let processes = members
        .into_iter()
        .chain(early.into_iter().map(|p| p.process));
    for process in processes {
        let left = deadline.saturating_duration_since(Instant::now());
        let ms = u32::try_from(left.as_millis()).unwrap_or(INFINITE - 1);
        // SAFETY: see the module comment.
        let status = unsafe { WaitForSingleObject(raw(&process), ms) };
        if status != WAIT_OBJECT_0 {
            tracing::debug!(status, "could not wait for a process to exit");
        }
    }
}

/// Ends the children of `program`, which has been ended itself, and theirs. The caller still holds a
/// handle to `program`.
pub(crate) fn end_children(program: u32) -> io::Result<Vec<Known>> {
    let mut ended = vec![Known::open(program)?];
    let mut next = 0;
    while let Some(parent) = ended.get(next) {
        let (pid, started) = (parent.pid, parent.started);
        for (child, _, _) in process_table()?.into_iter().filter(|(_, of, _)| *of == pid) {
            // Ids are given again: what is older than its parent had another one.
            if let Ok(child) = Known::open(child)
                && child.started >= started
                && !child.is_gone()
                && ended.iter().all(|known| known.pid != child.pid)
            {
                // SAFETY: see the module comment.
                check(unsafe { TerminateProcess(raw(&child.process), 1) })?;
                ended.push(child);
            }
        }
        next += 1;
    }
    ended.swap_remove(0);
    Ok(ended)
}

pub(crate) fn wide(value: &OsStr) -> io::Result<Vec<u16>> {
    let mut wide: Vec<u16> = value.encode_wide().collect();
    if wide.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a NUL character in a command, argument or path",
        ));
    }
    wide.push(0);
    Ok(wide)
}

fn size(cols: u16, rows: u16) -> COORD {
    COORD {
        X: i16::try_from(cols).unwrap_or(i16::MAX),
        Y: i16::try_from(rows).unwrap_or(i16::MAX),
    }
}

fn pipe() -> io::Result<(OwnedHandle, OwnedHandle)> {
    let mut read: HANDLE = null_mut();
    let mut write: HANDLE = null_mut();
    // SAFETY: two out-parameters, default security (not inheritable).
    check(unsafe { CreatePipe(&mut read, &mut write, null(), 0) })?;
    Ok((owned(read)?, owned(write)?))
}

/// A pseudo console. `close` ends what is attached to it and the output stream.
#[derive(Debug)]
pub(crate) struct Console(Mutex<Option<HPCON>>);

impl Console {
    fn handle(&self) -> std::sync::MutexGuard<'_, Option<HPCON>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn resize(&self, cols: u16, rows: u16) -> io::Result<()> {
        let guard = self.handle();
        let Some(console) = *guard else {
            return Err(io::Error::other("the terminal has exited"));
        };
        // SAFETY: the console stays open while the lock is held.
        let result = unsafe { ResizePseudoConsole(console, size(cols, rows)) };
        if result < 0 {
            return Err(io::Error::from_raw_os_error(result));
        }
        Ok(())
    }

    /// Before Windows 11 24H2 this waits until the output has been read, so the output pipe
    /// must be drained while it runs.
    pub(crate) fn close(&self) {
        let console = self.handle().take();
        if let Some(console) = console {
            // SAFETY: taken out of the lock, so it is closed exactly once.
            unsafe { ClosePseudoConsole(console) };
        }
    }
}

impl Drop for Console {
    fn drop(&mut self) {
        self.close();
    }
}

#[derive(Debug)]
pub(crate) struct Process {
    handle: OwnedHandle,
    pub(crate) pid: u32,
}

impl Process {
    /// Blocks until the process ends and returns its exit code.
    pub(crate) fn wait(&self) -> io::Result<i32> {
        // SAFETY: see the module comment.
        if unsafe { WaitForSingleObject(raw(&self.handle), INFINITE) } != WAIT_OBJECT_0 {
            return Err(io::Error::last_os_error());
        }
        let mut code = 0;
        // SAFETY: see the module comment.
        check(unsafe { GetExitCodeProcess(raw(&self.handle), &mut code) })?;
        // Shown as a signed number, so 0xC000013A reads as the clients know it.
        Ok(code as i32)
    }

    /// Succeeds for a process that has already ended.
    pub(crate) fn terminate(&self) -> io::Result<()> {
        // SAFETY: see the module comment.
        let ended = check(unsafe { TerminateProcess(raw(&self.handle), 1) });
        // SAFETY: see the module comment.
        ended.or_else(
            |error| match unsafe { WaitForSingleObject(raw(&self.handle), 0) } {
                WAIT_OBJECT_0 => Ok(()),
                _ => Err(error),
            },
        )
    }
}

/// `K=V` entries, NUL separated and sorted as Windows expects.
fn environment_block<'a>(env: impl Iterator<Item = (&'a str, &'a str)>) -> Vec<u16> {
    let mut entries: Vec<_> = env
        .filter(|(k, v)| !k.is_empty() && !k.contains('\0') && !v.contains('\0'))
        .collect();
    entries.sort_by_cached_key(|(k, _)| k.to_uppercase());
    let mut block = Vec::new();
    for (key, value) in entries {
        block.extend(key.encode_utf16());
        block.push(u16::from(b'='));
        block.extend(value.encode_utf16());
        block.push(0);
    }
    if block.is_empty() {
        block.push(0);
    }
    block.push(0);
    block
}

struct Attributes(Vec<usize>);

impl Attributes {
    fn new(count: u32) -> io::Result<Self> {
        let mut bytes = 0;
        // SAFETY: the sizing call; it fails by design and only writes `bytes`.
        unsafe { InitializeProcThreadAttributeList(null_mut(), count, 0, &mut bytes) };
        let mut list = Self(vec![0; bytes.div_ceil(size_of::<usize>())]);
        // SAFETY: the buffer has the size just asked for.
        check(unsafe { InitializeProcThreadAttributeList(list.pointer(), count, 0, &mut bytes) })?;
        Ok(list)
    }

    fn pointer(&mut self) -> *mut c_void {
        self.0.as_mut_ptr().cast()
    }

    /// `value` must stay alive until the process has been created.
    fn set(&mut self, attribute: u32, value: *const c_void, bytes: usize) -> io::Result<()> {
        // SAFETY: the list is initialized; the caller keeps `value` alive.
        check(unsafe {
            UpdateProcThreadAttribute(
                self.pointer(),
                0,
                attribute as usize,
                value,
                bytes,
                null_mut(),
                null(),
            )
        })
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: initialized in `new`.
        unsafe { DeleteProcThreadAttributeList(self.pointer()) };
    }
}

pub(crate) struct ConsoleChild {
    pub(crate) console: Console,
    pub(crate) input: File,
    pub(crate) output: File,
    pub(crate) process: Process,
}

/// Starts a process on a new pseudo console.
pub(crate) fn spawn_console<'a>(
    application: &OsStr,
    command_line: &OsStr,
    cwd: &OsStr,
    env: impl Iterator<Item = (&'a str, &'a str)>,
    (cols, rows): (u16, u16),
) -> io::Result<ConsoleChild> {
    // A parent that ignores Ctrl+C passes that on to its children, and Ctrl+C typed into a
    // terminal would then do nothing.
    static CTRL_C: Once = Once::new();
    CTRL_C.call_once(|| {
        // SAFETY: removes the "ignore Ctrl+C" flag; no handler is installed.
        unsafe { SetConsoleCtrlHandler(None, 0) };
    });

    let (input_read, input_write) = pipe()?;
    let (output_read, output_write) = pipe()?;
    let mut handle: HPCON = 0;
    // SAFETY: both pipe ends are open; the console duplicates them.
    let result = unsafe {
        CreatePseudoConsole(
            size(cols, rows),
            raw(&input_read),
            raw(&output_write),
            0,
            &mut handle,
        )
    };
    if result < 0 {
        return Err(io::Error::from_raw_os_error(result));
    }
    let console = Console(Mutex::new(Some(handle)));
    drop((input_read, output_write));

    let mut attributes = Attributes::new(1)?;
    attributes.set(
        PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE,
        handle as *const c_void,
        size_of::<HPCON>(),
    )?;

    // SAFETY: an all-zero STARTUPINFOEXW is valid.
    let mut startup: STARTUPINFOEXW = unsafe { std::mem::zeroed() };
    startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    // Null standard handles, so the child does not inherit a redirected server's.
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup.lpAttributeList = attributes.pointer();

    let application = wide(application)?;
    let mut command_line = wide(command_line)?;
    let cwd = wide(cwd)?;
    let environment = environment_block(env);
    // SAFETY: an all-zero PROCESS_INFORMATION is valid as an out-parameter.
    let mut info: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: all strings are NUL terminated and alive; no handles are inherited.
    check(unsafe {
        CreateProcessW(
            application.as_ptr(),
            command_line.as_mut_ptr(),
            null(),
            null(),
            0,
            EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT,
            environment.as_ptr().cast(),
            cwd.as_ptr(),
            &startup.StartupInfo,
            &mut info,
        )
    })?;
    drop(owned(info.hThread)?);
    Ok(ConsoleChild {
        console,
        input: File::from(input_write),
        output: File::from(output_read),
        process: Process {
            handle: owned(info.hProcess)?,
            pid: info.dwProcessId,
        },
    })
}
