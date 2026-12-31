# PC Info

PC Info is a local-first system monitor with a native Rust backend and a responsive, macOS-inspired dashboard. It samples live system statistics and serves the dashboard on your machine; it does not send telemetry or make external requests.

## Features

- Live CPU utilization, processor and graphics adapter model, logical cores, current frequency, load averages, and per-core activity.
- RAM usage and available memory, plus swap/virtual-memory usage.
- Mounted-volume capacity, used space, and free space.
- Hardware temperature sensors when exposed by the operating system and permitted to the current user.
- System name, operating system, kernel, uptime, and network traffic totals.
- Performance history charts, refresh controls, pause/resume, light/dark appearance, and JSON snapshot export.
- Responsive navigation and layout for desktop and mobile screens.

## Requirements

- Rust 1.70 or newer (standard library only; no third-party crates).
- Linux for the current live metrics implementation (`/proc`, `/sys`, `df`, and `uname`). The macOS-inspired styling describes the interface; macOS and Windows metric collection are not implemented yet.

## Run

A prebuilt Linux x86_64 executable is included as `PC-Info-linux-x86_64`. Run it from a terminal:

```sh
./PC-Info-linux-x86_64
```

Then open [http://127.0.0.1:8765](http://127.0.0.1:8765). To build from source instead:

```sh
cargo run --release
```

The server binds to loopback by default. To choose another port or make the dashboard available on your LAN, pass options explicitly:

```sh
cargo run --release -- --host 0.0.0.0 --port 8765
```

Temperature readings depend on hardware, kernel drivers, and permissions. In virtual machines or systems that do not expose sensor data, the dashboard shows an unavailable state instead of inventing a reading.

## API

- `GET /api/system` — current hardware, memory, disk, temperature, network, and uptime readings as JSON.
- `GET /api/health` — basic service health.

PC Info is a lightweight monitor, not a hardware stress test or diagnostic utility. The app uses only Rust's standard library and Linux-provided system interfaces/utilities.

## Windows 11 Task Manager-style app (Blood)

A separate Blood-language Windows project is in [`task-manager-blood/`](task-manager-blood/README.md). It has a native Task Manager-inspired UI, live Win32 metrics and a process list with End task. Its Windows build is not compiled or tested in this Linux workspace; see the Blood project README for the supported build setup and feature limitations.
