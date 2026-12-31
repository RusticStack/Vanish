# vanish-machine

What the Vanish server does with the computer it runs on. Windows first, then Linux. Every function
returns the outputs and errors of `vanish-contracts`. Nothing here runs while nobody watches, asks
or holds a guard.

## Covers

| Part | Type | Notes |
| --- | --- | --- |
| Open in an editor, reveal in the file manager, open a web page | `Editors` | Blocking workers share the installed list. Each scan reads an installation folder at most once. No shell is used, except PowerShell from WSL. |
| Processes below the server, ending one | `Processes` | Read only while a `Watch` lives. A process is known by id and start time. |
| Processors, memory, volumes and how short they are | `HostResources` | Recent pressure readings are shared between the gauge and background work waiting to start. |
| Local web servers of agents and terminals | `LocalServers` | Scanned on demand and while watched. Only configured addresses get HTTP requests. |
| Keep the computer awake | `KeepAwake` | Hold an `Awake` guard while a chat works. Ends some time after the last one, to bridge the pause between two runs. |

`src/sys.rs` is the only module with `unsafe` code. It holds the Windows calls.

`watch_alerts` shares a first reading and follows `watch_pressure` while a gauge is visible or
work is running. On an idle machine, Windows memory notifications or Linux pressure stall triggers
can wake a reading. Admission checks also update the warnings. Elevated memory warnings and
all severe warnings get a recovery check. The last listener releases the OS waits.
Where a kernel denies triggers, the next reading comes on demand. A change to free disk space
alone has no OS trigger.

A volume query shares its answer only with callers already waiting for it. Linux placement
uses the least RAM available under the hard limits of the intended agent slice and its ancestors.

Listener checks share a fresh scan. Windows uses the provider’s job members. Linux follows
registered agent scopes and supervised descendants, inspecting only relevant file descriptors.
An incomplete scan of an agent keeps its session open until a later check can decide.

## Protect this PC

`HostResources::protect` enables admission checks. No new timer runs while nobody asks or waits.
Two readings of the same shortage at least two seconds apart slow new work. Missing readings
cannot confirm a shortage. Turning protection off releases waiters immediately.

In addition to low space on Vanish volumes, the checks cover less than 10% idle processor time
and less than 8% available memory. Those warnings clear at 15% idle and 12% available respectively,
unless the kernel still reports contention. Linux also checks pressure stall information and
cgroup limits. Windows checks the physical disk queue and reads processor time across every
processor group. Only the temporary reader changes its own group on large Windows systems.

## Missing

- The snapshot of the processes names no power state and no memory of the desktop app.
- On Windows, the local servers of agents are not listed, and a server cannot be stopped from the
  list.
- Windows reports memory and disk space when protection is off. Its disk queue is an instantaneous reading.
- On Linux, listeners come from `/proc` only. There is no fallback to `lsof`.
- `HostResources` knows the heaviest agents only when the caller passes their control groups.
