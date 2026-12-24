# vanish-machine

What the Vanish server does with the computer it runs on. Windows first, then Linux. Every function
returns the outputs and errors of `vanish-contracts`. Nothing here runs while nobody watches, asks
or holds a guard.

## Covers

| Part | Type | Notes |
| --- | --- | --- |
| Open in an editor, reveal in the file manager, open a web page | `Editors` | The installed editors are looked up on blocking threads and cached. No shell is used, except PowerShell from WSL. |
| Processes below the server, their history, ending one | `Processes` | One reading per second while a `Watch` lives. A process is known by id and start time. |
| Processors, memory, volumes and how short they are | `HostResources` | Snapshot cached for five seconds. Pressure is graded only while watched. |
| Local web servers of agents and terminals | `LocalServers` | One scan every three seconds while watched. Listeners are never requested, only configured addresses are. |
| Keep the computer awake | `KeepAwake` | Hold an `Awake` guard while a chat works. Ends a minute after the last one. |
| Free space, reclaimable size, copy-on-write | `disk_space`, `reclaimable_bytes`, `disable_copy_on_write` | For the storage screen and the database folder. |

`src/sys.rs` is the only module with `unsafe` code. It holds the Windows calls.

## Missing

- `server.getTraceDiagnostics`: it only reads the trace file, which Vanish does not write.
- The power state (battery, idle, locked) and the memory of the desktop app: that feed was the
  Electron app's.
- On Windows, the local servers of agents are not listed, and a server cannot be stopped from the
  list. Both are as before.
- On Windows, only the pressure on disks is known. The system has no counters for stalls.
- On Linux, listeners come from `/proc` only. There is no fallback to `lsof`.
- On Linux, a chat is not told that its server was stopped by the user.
- `HostResources` knows the heaviest agents only when the caller passes their control groups.

## Replaces

In `apps/server/src`:

- `process/externalLauncher.ts`, `process/windowsShellOpen*.ts`, `process/launchedChild.ts`
- `diagnostics/ProcessDiagnostics.ts`, `diagnostics/ProcessResourceMonitor.ts`
- `resourceTelemetry/`: `HostResources.ts`, `ResourceTelemetryHistory.ts`, `windowsFixedDrives.ts`
  and the native monitor
- `process/windowsTcpListeners.ts`, `preview/PortScanner.ts`
- `background/KeepAwake.ts`, `background/windowsKeepAwake.ts`
