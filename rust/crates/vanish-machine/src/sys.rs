//! The Win32 calls that have no safe wrapper. This is the only module of the crate with `unsafe`
//! code.
//!
//! SAFETY, for every block below: a handle comes from `open` and lives in an `OwnedHandle` that
//! outlives the call, every pointer points at a live local of the size passed with it, buffers are
//! aligned for what is read from them, and wide strings are NUL terminated by `wide`.
#![allow(unsafe_code)]

use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
use std::path::Path;
use std::ptr::{null, null_mut};

use windows_sys::Wdk::System::Threading::{
    NtQueryInformationProcess, ProcessCommandLineInformation,
};
use windows_sys::Win32::Foundation::{
    ERROR_INSUFFICIENT_BUFFER, ERROR_MORE_DATA, FILETIME, HANDLE, UNICODE_STRING,
};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCPROW_OWNER_PID, TCP_TABLE_OWNER_PID_LISTENER,
};
use windows_sys::Win32::Networking::WinSock::{AF_INET, AF_INET6};
use windows_sys::Win32::Storage::FileSystem::{
    GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
};
use windows_sys::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
};
use windows_sys::Win32::System::Memory::{
    CreateMemoryResourceNotification, HighMemoryResourceNotification, LowMemoryResourceNotification,
};
use windows_sys::Win32::System::Performance::{
    PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_VALID_DATA, PDH_RAW_COUNTER, PdhAddEnglishCounterW,
    PdhCloseQuery, PdhCollectQueryData, PdhGetRawCounterValue, PdhOpenQueryW,
};
use windows_sys::Win32::System::Power::{
    ES_CONTINUOUS, ES_SYSTEM_REQUIRED, GetSystemPowerStatus, SYSTEM_POWER_STATUS,
    SetThreadExecutionState,
};
use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CLASSES_ROOT, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_ROUTINE_FLAGS,
    RRF_NOEXPAND, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ, RegGetValueW,
};
use windows_sys::Win32::System::RemoteDesktop::{
    ProcessIdToSessionId, WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION, WTS_SESSIONSTATE_LOCK,
    WTSFreeMemory, WTSINFOEXW, WTSQuerySessionInformationW, WTSSessionInfoEx,
};
use windows_sys::Win32::System::SystemInformation::{
    GROUP_AFFINITY, GlobalMemoryStatusEx, MEMORYSTATUSEX,
};
use windows_sys::Win32::System::Threading::{
    ALL_PROCESSOR_GROUPS, CloseThreadpoolWait, CreateThreadpoolWait, GetActiveProcessorCount,
    GetActiveProcessorGroupCount, GetCurrentThread, GetProcessIoCounters, GetProcessTimes,
    GetSystemTimes, IO_COUNTERS, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
    PTP_CALLBACK_INSTANCE, PTP_WAIT, SetThreadGroupAffinity, SetThreadpoolWait, TerminateProcess,
    WaitForThreadpoolWaitCallbacks,
};
use windows_sys::Win32::System::WindowsProgramming::DRIVE_FIXED;
use windows_sys::Win32::UI::Shell::{
    SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

fn check(ok: i32) -> io::Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn wide(text: &str) -> Vec<u16> {
    let end = text.find('\0').unwrap_or(text.len());
    text[..end].encode_utf16().chain([0]).collect()
}

fn text(wide: &[u16]) -> String {
    let end = wide.iter().position(|&c| c == 0).unwrap_or(wide.len());
    String::from_utf16_lossy(&wide[..end])
}

fn raw(handle: &OwnedHandle) -> HANDLE {
    handle.as_raw_handle() as HANDLE
}

fn open(pid: u32, access: u32) -> io::Result<OwnedHandle> {
    // SAFETY: plain call.
    let handle = unsafe { OpenProcess(access, 0, pid) };
    if handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a fresh, valid handle that nothing else owns.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle as RawHandle) })
}

/// 100 ns units.
fn ticks(time: FILETIME) -> u64 {
    u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime)
}

/// Whether this server runs in session 0, which has no desktop to show a window on.
pub(crate) fn is_service_session() -> bool {
    let mut session = u32::MAX;
    // SAFETY: one out-parameter.
    unsafe { ProcessIdToSessionId(std::process::id(), &mut session) != 0 && session == 0 }
}

/// Whether the battery saver is on, and whether the computer runs on its battery.
pub(crate) fn power() -> io::Result<(bool, bool)> {
    let mut status = SYSTEM_POWER_STATUS::default();
    // SAFETY: one out-parameter.
    check(unsafe { GetSystemPowerStatus(&mut status) })?;
    Ok((status.SystemStatusFlag == 1, status.ACLineStatus == 0))
}

/// Whether the session of this server shows the lock screen.
pub(crate) fn is_locked() -> io::Result<bool> {
    let (mut buffer, mut size) = (null_mut(), 0);
    // SAFETY: two out-parameters.
    check(unsafe {
        WTSQuerySessionInformationW(
            WTS_CURRENT_SERVER_HANDLE,
            WTS_CURRENT_SESSION,
            WTSSessionInfoEx,
            &mut buffer,
            &mut size,
        )
    })?;
    let whole = size as usize >= size_of::<WTSINFOEXW>();
    // SAFETY: the system filled `size` bytes, which are freed once, after they were copied.
    let info = unsafe {
        let info = whole.then(|| buffer.cast::<WTSINFOEXW>().read_unaligned());
        WTSFreeMemory(buffer.cast());
        info
    };
    Ok(info.is_some_and(|info| {
        // SAFETY: level 1 is what the union holds, and any bits are valid numbers.
        let flags = unsafe { info.Data.WTSInfoExLevel1.SessionFlags };
        info.Level == 1 && flags as u32 == WTS_SESSIONSTATE_LOCK
    }))
}

/// Opens a file, folder or address with its default verb. Blocks, and may hang; run it on a
/// thread of its own.
pub(crate) fn shell_open(target: &str) -> io::Result<()> {
    let target = wide(target);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        // The thread ends right after the call, so nothing may be left to it.
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpFile: target.as_ptr(),
        nShow: SW_SHOWNORMAL,
        ..Default::default()
    };
    // SAFETY: COM is set up and torn down on this thread only; `info` is filled in as documented.
    unsafe {
        let mode = COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE;
        let com = CoInitializeEx(null(), mode as u32);
        let opened = check(ShellExecuteExW(&mut info));
        if com >= 0 {
            CoUninitialize();
        }
        opened
    }
}

/// A string below HKEY_CLASSES_ROOT; an empty name reads the default value.
pub(crate) fn classes_root(key: &str, name: &str) -> Option<String> {
    let kinds = RRF_NOEXPAND | RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ;
    registry(HKEY_CLASSES_ROOT, key, name, kinds)
}

/// The `PATH` that a program started now would get: the computer's, then the user's.
pub fn saved_paths() -> Vec<String> {
    const COMPUTER: &str = r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment";
    [
        (HKEY_LOCAL_MACHINE, COMPUTER),
        (HKEY_CURRENT_USER, "Environment"),
    ]
    .into_iter()
    // Without `RRF_NOEXPAND` Windows fills in variables such as `%USERPROFILE%`.
    .filter_map(|(root, key)| registry(root, key, "Path", RRF_RT_REG_SZ))
    .collect()
}

fn registry(root: HKEY, key: &str, name: &str, kinds: REG_ROUTINE_FLAGS) -> Option<String> {
    let (key, name) = (wide(key), wide(name));
    let mut buffer = vec![0u16; 1024];
    loop {
        let mut bytes = size_of_val(buffer.as_slice()) as u32;
        // SAFETY: see the module comment.
        let status = unsafe {
            RegGetValueW(
                root,
                key.as_ptr(),
                name.as_ptr(),
                kinds,
                null_mut(),
                buffer.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        match status {
            0 => return Some(text(&buffer).trim().to_owned()),
            ERROR_MORE_DATA if buffer.len() < 32 * 1024 => buffer.resize(32 * 1024, 0),
            _ => return None,
        }
    }
}

pub(crate) struct ProcessTimes {
    /// 100 ns units since 1601.
    pub(crate) started: u64,
    /// 100 ns units.
    pub(crate) cpu: u64,
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct ProcessUsage {
    pub(crate) resident_bytes: u64,
    pub(crate) committed_bytes: u64,
    pub(crate) read_bytes: u64,
    pub(crate) written_bytes: u64,
}

/// A process opened with the least access there is. Asking for more, such as reading its memory,
/// makes anti-cheat drivers act.
pub(crate) struct Process(OwnedHandle);

impl Process {
    pub(crate) fn open(pid: u32) -> io::Result<Self> {
        open(pid, PROCESS_QUERY_LIMITED_INFORMATION).map(Self)
    }

    pub(crate) fn times(&self) -> io::Result<ProcessTimes> {
        times(&self.0)
    }

    pub(crate) fn usage(&self) -> ProcessUsage {
        let mut memory = PROCESS_MEMORY_COUNTERS::default();
        let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        // SAFETY: see the module comment. A failed call leaves the zeros.
        unsafe { K32GetProcessMemoryInfo(raw(&self.0), &mut memory, size) };
        let mut io = IO_COUNTERS::default();
        // SAFETY: see the module comment.
        unsafe { GetProcessIoCounters(raw(&self.0), &mut io) };
        ProcessUsage {
            resident_bytes: memory.WorkingSetSize as u64,
            committed_bytes: memory.PagefileUsage as u64,
            read_bytes: io.ReadTransferCount,
            written_bytes: io.WriteTransferCount,
        }
    }

    pub(crate) fn command_line(&self) -> Option<String> {
        // A UNICODE_STRING followed by its characters, at most 64 KiB.
        let mut buffer = vec![0usize; (size_of::<UNICODE_STRING>() + 65_536) / size_of::<usize>()];
        let mut used = 0;
        // SAFETY: see the module comment.
        let status = unsafe {
            NtQueryInformationProcess(
                raw(&self.0),
                ProcessCommandLineInformation,
                buffer.as_mut_ptr().cast(),
                size_of_val(buffer.as_slice()) as u32,
                &mut used,
            )
        };
        if status < 0 {
            return None;
        }
        // SAFETY: the call succeeded, so the buffer starts with this struct.
        let header = unsafe { &*buffer.as_ptr().cast::<UNICODE_STRING>() };
        let start = size_of::<UNICODE_STRING>() / size_of::<usize>();
        let units = usize::from(header.Length) / 2;
        let characters = buffer.get(start..)?;
        // SAFETY: the characters follow the struct in the same buffer; the length is checked.
        let characters = unsafe {
            std::slice::from_raw_parts(
                characters.as_ptr().cast::<u16>(),
                units.min(size_of_val(characters) / 2),
            )
        };
        Some(String::from_utf16_lossy(characters))
    }
}

fn times(process: &OwnedHandle) -> io::Result<ProcessTimes> {
    let zero = FILETIME::default();
    let (mut started, mut ended, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: see the module comment.
    check(unsafe {
        GetProcessTimes(
            raw(process),
            &mut started,
            &mut ended,
            &mut kernel,
            &mut user,
        )
    })?;
    Ok(ProcessTimes {
        started: ticks(started),
        cpu: ticks(kernel) + ticks(user),
    })
}

/// Ends the process if `is_expected` accepts its start time. The check and the end use one handle, so
/// a reused id cannot get in between.
pub(crate) fn terminate(pid: u32, is_expected: impl Fn(u64) -> bool) -> io::Result<()> {
    let process = open(pid, PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE)?;
    if !is_expected(times(&process)?.started) {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "another process has this id now",
        ));
    }
    // SAFETY: see the module comment.
    check(unsafe { TerminateProcess(raw(&process), 1) })
}

fn system_times() -> io::Result<(u64, u64)> {
    let zero = FILETIME::default();
    let (mut idle, mut kernel, mut user) = (zero, zero, zero);
    // SAFETY: three out-parameters.
    check(unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) })?;
    // Kernel time includes idle time.
    Ok((ticks(idle), ticks(kernel) + ticks(user)))
}

/// Above 64 processors GetSystemTimes sees only the calling thread's primary group.
/// Change groups on a short-lived reader, never on a runtime or provider thread.
pub(crate) fn cpu_times() -> Option<(u64, u64, Vec<u32>)> {
    // SAFETY: plain calls.
    let count = unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) };
    if count == 0 {
        return None;
    }
    if count <= 64 {
        let (idle, total) = system_times().ok()?;
        return Some((idle, total, vec![count]));
    }
    std::thread::Builder::new()
        .name("vanish-cpu".to_owned())
        .spawn(move || {
            let mut idle = 0u64;
            let mut total = 0u64;
            let mut sizes = Vec::new();
            // SAFETY: plain call.
            let groups = unsafe { GetActiveProcessorGroupCount() };
            for group in 0..groups {
                // SAFETY: group number is below the active group count.
                let size = unsafe { GetActiveProcessorCount(group) };
                if size == 0 || size > usize::BITS {
                    return None;
                }
                let affinity = GROUP_AFFINITY {
                    Group: group,
                    Mask: usize::MAX >> (usize::BITS - size),
                    ..Default::default()
                };
                // SAFETY: the calling thread owns the live input, the output is optional.
                check(unsafe { SetThreadGroupAffinity(GetCurrentThread(), &affinity, null_mut()) })
                    .ok()?;
                let (free, all) = system_times().ok()?;
                idle = idle.checked_add(free)?;
                total = total.checked_add(all)?;
                sizes.push(size);
            }
            (sizes.iter().sum::<u32>() == count).then_some((idle, total, sizes))
        })
        .ok()?
        .join()
        .ok()?
}

/// Outstanding requests on the physical disks, including those from other programs.
/// This instantaneous gauge needs no second collection by PDH.
pub(crate) fn disk_queue() -> Option<u64> {
    let path = wide(r"\PhysicalDisk(_Total)\Current Disk Queue Length");
    let (mut query, mut counter) = (null_mut(), null_mut());
    let mut value = PDH_RAW_COUNTER::default();
    // SAFETY: the query and its counter stay on this thread. Closing the query frees both.
    unsafe {
        if PdhOpenQueryW(null(), 0, &mut query) != 0 {
            return None;
        }
        let valid = PdhAddEnglishCounterW(query, path.as_ptr(), 0, &mut counter) == 0
            && PdhCollectQueryData(query) == 0
            && PdhGetRawCounterValue(counter, null_mut(), &mut value) == 0
            && matches!(value.CStatus, PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA);
        PdhCloseQuery(query);
        valid.then_some(())?;
        u64::try_from(value.FirstValue).ok()
    }
}

/// A one-shot kernel notification. Cancelling the future also cancels the thread pool wait.
pub(crate) async fn memory_notification(low: bool) -> io::Result<()> {
    use std::sync::Arc;
    use tokio::sync::Notify;

    struct Waiting {
        wait: PTP_WAIT,
        _event: OwnedHandle,
        signal: Arc<Notify>,
    }

    impl Drop for Waiting {
        fn drop(&mut self) {
            // SAFETY: disarm first, then drain callbacks before either the context or handle goes.
            unsafe {
                SetThreadpoolWait(self.wait, null_mut(), null());
                WaitForThreadpoolWaitCallbacks(self.wait, 1);
                CloseThreadpoolWait(self.wait);
            }
        }
    }

    unsafe extern "system" fn wake(
        _: PTP_CALLBACK_INSTANCE,
        context: *mut std::ffi::c_void,
        _: PTP_WAIT,
        _: u32,
    ) {
        // SAFETY: Waiting owns this Notify until every callback has returned.
        unsafe { &*context.cast::<Notify>() }.notify_one();
    }

    fn register(low: bool) -> io::Result<Waiting> {
        let kind = if low {
            LowMemoryResourceNotification
        } else {
            HighMemoryResourceNotification
        };
        // SAFETY: only the two documented notification kinds are passed.
        let handle = unsafe { CreateMemoryResourceNotification(kind) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: the successful call transfers a fresh handle to the caller.
        let event = unsafe { OwnedHandle::from_raw_handle(handle) };
        let signal = Arc::new(Notify::new());
        let context = Arc::as_ptr(&signal).cast_mut().cast();
        // SAFETY: the context is stable and owned by Waiting, also on cancellation.
        let wait = unsafe { CreateThreadpoolWait(Some(wake), context, null()) };
        if wait == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: event is a live waitable handle and no timeout is needed.
        unsafe { SetThreadpoolWait(wait, raw(&event), null()) };
        Ok(Waiting {
            wait,
            _event: event,
            signal,
        })
    }

    let waiting = register(low)?;
    waiting.signal.notified().await;
    Ok(())
}

/// Total and available memory in bytes.
pub(crate) fn memory() -> io::Result<(u64, u64)> {
    let mut status = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: the struct carries its size.
    check(unsafe { GlobalMemoryStatusEx(&mut status) })?;
    Ok((status.ullTotalPhys, status.ullAvailPhys))
}

/// The bytes this user may still write at `path`, and the size of the volume.
pub(crate) fn disk_space(path: &Path) -> io::Result<(u64, u64)> {
    let path = wide(&path.to_string_lossy());
    let (mut free, mut total) = (0, 0);
    // SAFETY: see the module comment.
    check(unsafe { GetDiskFreeSpaceExW(path.as_ptr(), &mut free, &mut total, null_mut()) })?;
    Ok((free, total))
}

/// The roots of the built-in drives with the labels their owner gave them.
pub(crate) fn fixed_drives() -> Vec<(String, Option<String>)> {
    // SAFETY: plain call.
    let drives = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|bit| drives & 1 << bit != 0)
        .map(|bit| format!("{}:\\", char::from(b'A' + bit)))
        .filter_map(|root| {
            let name = wide(&root);
            // SAFETY: see the module comment.
            if unsafe { GetDriveTypeW(name.as_ptr()) } != DRIVE_FIXED {
                return None;
            }
            let mut label = [0u16; 261];
            // SAFETY: only the label is asked for.
            let ok = unsafe {
                GetVolumeInformationW(
                    name.as_ptr(),
                    label.as_mut_ptr(),
                    label.len() as u32,
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    0,
                )
            };
            let label = text(&label).trim().to_owned();
            Some((root, (ok != 0 && !label.is_empty()).then_some(label)))
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Listener {
    pub(crate) address: IpAddr,
    pub(crate) port: u16,
    pub(crate) pid: u32,
}

/// Every listening TCP socket. Fails as a whole: half a table could hide who else has a port.
pub(crate) fn tcp_listeners() -> io::Result<Vec<Listener>> {
    let port = |port: u32| u16::from_be(port as u16);
    let mut listeners: Vec<Listener> = tcp_table::<MIB_TCPROW_OWNER_PID>(AF_INET)?
        .iter()
        .map(|row| Listener {
            address: IpAddr::V4(Ipv4Addr::from(row.dwLocalAddr.to_ne_bytes())),
            port: port(row.dwLocalPort),
            pid: row.dwOwningPid,
        })
        .collect();
    let v6 = tcp_table::<MIB_TCP6ROW_OWNER_PID>(AF_INET6)?;
    listeners.extend(v6.iter().map(|row| Listener {
        address: IpAddr::V6(Ipv6Addr::from(row.ucLocalAddr)),
        port: port(row.dwLocalPort),
        pid: row.dwOwningPid,
    }));
    Ok(listeners)
}

/// `Row` must be the row type of the listener table of `family`: plain integers after a u32 count.
fn tcp_table<Row: Copy>(family: u16) -> io::Result<Vec<Row>> {
    let mut bytes = 16 * 1024;
    for _ in 0..8 {
        let mut buffer = vec![0u32; (bytes as usize).div_ceil(4)];
        bytes = size_of_val(buffer.as_slice()) as u32;
        // SAFETY: see the module comment.
        let status = unsafe {
            GetExtendedTcpTable(
                buffer.as_mut_ptr().cast(),
                &mut bytes,
                0,
                u32::from(family),
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            )
        };
        if status == ERROR_INSUFFICIENT_BUFFER {
            continue;
        }
        if status != 0 {
            return Err(io::Error::from_raw_os_error(status as i32));
        }
        let (Some(&count), Some(rows)) = (buffer.first(), buffer.get(1..)) else {
            break;
        };
        let count = count as usize;
        let available = (bytes as usize).min(size_of_val(buffer.as_slice()));
        if count > available.saturating_sub(size_of::<u32>()) / size_of::<Row>() {
            return Err(io::Error::other("incomplete TCP listener table"));
        }
        // SAFETY: both row types consist of u32 and byte fields, so a u32 buffer aligns them, and
        // the count is limited to the buffer.
        return Ok(
            unsafe { std::slice::from_raw_parts(rows.as_ptr().cast::<Row>(), count) }.to_vec(),
        );
    }
    Err(io::Error::other(
        "the table of listening sockets kept growing",
    ))
}

/// Keeps the computer from sleeping, or allows it again. The state belongs to the calling thread
/// and ends with it.
pub(crate) fn keep_awake(on: bool) -> io::Result<()> {
    let state = if on {
        ES_CONTINUOUS | ES_SYSTEM_REQUIRED
    } else {
        ES_CONTINUOUS
    };
    // SAFETY: plain call.
    if unsafe { SetThreadExecutionState(state) } == 0 {
        return Err(io::Error::other("Windows refused to stay awake"));
    }
    Ok(())
}
