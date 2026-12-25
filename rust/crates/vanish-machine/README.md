# vanish-machine

What the Vanish server does with the computer it runs on. Windows first, then Linux. Every function
returns the outputs and errors of `vanish-contracts`. Nothing here runs while nobody watches, asks
or holds a guard.

## Covers

| Part | Type | Notes |
| --- | --- | --- |
| Open in an editor, reveal in the file manager, open a web page | `Editors` | The installed editors are looked up on blocking threads and cached. No shell is used, except PowerShell from WSL. |
| Processes below the server, ending one | `Processes` | Read only while a `Watch` lives. A process is known by id and start time. |
| Processors, memory, volumes and how short they are | `HostResources` | A snapshot is kept for a moment. Pressure is graded only while watched. |
| Local web servers of agents and terminals | `LocalServers` | Scanned only while watched. Listeners are never requested, only configured addresses are. |
| Keep the computer awake | `KeepAwake` | Hold an `Awake` guard while a chat works. Ends some time after the last one, to bridge the pause between two runs. |

`src/sys.rs` is the only module with `unsafe` code. It holds the Windows calls.

## Missing

- The snapshot of the processes names no power state and no memory of the desktop app.
- On Windows, the local servers of agents are not listed, and a server cannot be stopped from the
  list.
- On Windows, only the pressure on disks is known. The system has no counters for stalls.
- On Linux, listeners come from `/proc` only. There is no fallback to `lsof`.
- `HostResources` knows the heaviest agents only when the caller passes their control groups.
