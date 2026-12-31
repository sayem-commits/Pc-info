# Task Manager — Blood edition

A new native Windows system-monitor app, written primarily in **Blood**, with a dark Windows 11 Task Manager-inspired interface. It is a separate project from the earlier Rust PC Info app.

## Live features implemented

- One-second CPU utilization, logical processor count, memory total/used/available, Windows system-drive capacity, network adapter byte totals, uptime, process count and thread count.
- Live process table with executable name, PID, CPU, working set, thread count, CPU-oriented sorting, and an **End task** action.
- Performance page with CPU, RAM, storage, network, GPU adapter name and hardware summary.
- Windows 11-style left navigation for Processes, Performance, App history, Startup apps, Users, Details, and Services.
- Refresh and pause/resume controls.
- Blood owns the app state, interaction and native UI. `src/monitor_win.c` is a small Windows API adapter used for OS counters and process enumeration/termination across the FFI boundary.

## Honest limits

- **Windows CPU temperature is shown as unavailable.** Windows does not expose a consistent, permission-free CPU temperature counter on every device. This app does not invent values. A later version could add an optional vendor/WMI provider.
- App History, Startup apps, Users and Services are visible navigation sections; registry-backed startup inventory, per-app historical usage, and service management are not implemented yet. No services or startup settings are modified.
- The network figures are totals from active network adapters and can reset when an adapter is restarted.
- The performance page currently reports live totals; it does not yet retain chart history.

## Build on Windows 11

Blood's native Windows target and its desktop UI are experimental. Use a Blood Windows x86-64 toolchain, Visual Studio C++ Build Tools/Windows SDK, and Clang 16+ with `lld-link` available as required by that Blood release. Open PowerShell in this folder and run:

```powershell
blood build task.manager.main -o TaskManager.exe
.\TaskManager.exe
```

The project depends on Blood's `ui` package. `package.blood` requests its native FFI backend and compiles `src/monitor_win.c` only for Windows.

## Files

- `package.blood` — Blood package and Windows link configuration.
- `src/main.blood` — app state, live refresh loop, UI, navigation and interactions.
- `src/monitor_win.c` — Win32 system counters and process API adapter.

This source has not been compiled or run on Windows in this workspace. The current workspace is Linux and has no Blood compiler or Windows SDK; treat the Windows build command as the intended build path, not as a verified executable. Because of that limitation, this folder contains source—not a Windows `.exe`.
