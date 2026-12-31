use std::env;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const INDEX: &str = include_str!("../web/index.html");

#[derive(Clone, Default)]
struct CpuSnapshot {
    total: u64,
    idle: u64,
    cores: usize,
}

#[derive(Clone)]
struct AppState {
    previous_cpu: Arc<Mutex<Option<CpuSnapshot>>>,
    previous_cores: Arc<Mutex<Option<Vec<(u64, u64)>>>>,
    started: Instant,
}

fn main() {
    let mut host = "127.0.0.1".to_string();
    let mut port = 8765u16;
    let args: Vec<String> = env::args().collect();
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--host" | "-H" => {
                if let Some(value) = args.get(i + 1) { host = value.clone(); i += 1; }
            }
            "--port" | "-p" => {
                if let Some(value) = args.get(i + 1).and_then(|v| v.parse::<u16>().ok()) { port = value; i += 1; }
            }
            "--help" | "-h" => {
                println!("PC Info — real-time system monitor\n\nUsage: pc-info [--host ADDRESS] [--port PORT]\n\nDefaults to 127.0.0.1:8765. Use --host 0.0.0.0 to access from other devices.");
                return;
            }
            _ => {}
        }
        i += 1;
    }
    let bind = format!("{}:{}", host, port);
    let listener = match TcpListener::bind(&bind) {
        Ok(listener) => listener,
        Err(e) => { eprintln!("Could not listen on {bind}: {e}"); std::process::exit(1); }
    };
    println!("PC Info is running at http://{bind}");
    let state = AppState { previous_cpu: Arc::new(Mutex::new(None)), previous_cores: Arc::new(Mutex::new(None)), started: Instant::now() };
    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                let state = state.clone();
                thread::spawn(move || handle_connection(stream, state));
            }
            Err(e) => eprintln!("Connection error: {e}"),
        }
    }
}

fn handle_connection(mut stream: TcpStream, state: AppState) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let mut request = [0u8; 8192];
    let n = match stream.read(&mut request) { Ok(n) => n, Err(_) => return };
    let request = String::from_utf8_lossy(&request[..n]);
    let path = request.lines().next().and_then(|line| line.split_whitespace().nth(1)).unwrap_or("/");
    let (status, content_type, body) = match path.split('?').next().unwrap_or("/") {
        "/" | "/index.html" => ("200 OK", "text/html; charset=utf-8", INDEX.to_string()),
        "/api/system" => ("200 OK", "application/json; charset=utf-8", system_json(&state)),
        "/api/health" => ("200 OK", "application/json; charset=utf-8", "{\"status\":\"ok\"}".to_string()),
        _ => ("404 Not Found", "application/json; charset=utf-8", "{\"error\":\"not found\"}".to_string()),
    };
    let response = format!("HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\n\r\n", body.as_bytes().len());
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.write_all(body.as_bytes());
    let _ = stream.flush();
}

fn system_json(state: &AppState) -> String {
    let cpu_now = read_cpu_snapshot();
    let cpu_usage = {
        let mut previous = state.previous_cpu.lock().unwrap_or_else(|e| e.into_inner());
        let value = match &*previous {
            Some(old) if cpu_now.total > old.total => {
                let total = cpu_now.total - old.total;
                let idle = cpu_now.idle.saturating_sub(old.idle);
                (100.0 * (total.saturating_sub(idle) as f64) / total as f64).clamp(0.0, 100.0)
            }
            _ => 0.0,
        };
        *previous = Some(cpu_now.clone());
        value
    };
    let (mem_total, mem_used, mem_available, mem_swap_total, mem_swap_used) = read_memory();
    let disks = read_disks();
    let disk_total: u64 = disks.iter().map(|d| d.1).sum();
    let disk_used: u64 = disks.iter().map(|d| d.2).sum();
    let temperatures = read_temperatures();
    let temperature = temperatures.iter()
        .filter(|(name, value)| *value > 0.0 && {
            let label = name.to_ascii_lowercase();
            label.contains("cpu") || label.contains("package") || label.contains("processor") || label.contains("core")
        })
        .map(|(_, value)| *value)
        .fold(None, |max: Option<f64>, value| Some(max.map_or(value, |m| m.max(value))));
    let (network_rx, network_tx) = read_network();
    let (load1, load5, load15) = read_load();
    let uptime = read_uptime();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
    let hostname = read_hostname();
    let os = read_os();
    let cpu_name = read_cpu_name();
    let gpu_name = read_gpu_name();
    let cpu_freq = read_cpu_frequency();
    let boot_elapsed = state.started.elapsed().as_secs();

    let disks_json = disks.iter().map(|(name, total, used, available, mount)| format!(
        "{{\"name\":{},\"total\":{},\"used\":{},\"available\":{},\"mount\":{}}}",
        quote(name), total, used, available, quote(mount)
    )).collect::<Vec<_>>().join(",");
    let temps_json = temperatures.iter().map(|(name, value)| format!(
        "{{\"name\":{},\"celsius\":{:.1}}}", quote(name), value
    )).collect::<Vec<_>>().join(",");
    let cores_json = read_core_usages(&state).iter().map(|v| format!("{:.1}", v)).collect::<Vec<_>>().join(",");

    format!(r#"{{
        "timestamp":{now},
        "hostname":{},"os":{},"kernel":{},"gpu":{},
        "cpu":{{"name":{}, "usage":{:.1},"cores":{},"threads":{},"frequency_mhz":{},"load1":{load1:.2},"load5":{load5:.2},"load15":{load15:.2},"per_core":[{}]}},
        "memory":{{"total":{mem_total},"used":{mem_used},"available":{mem_available},"swap_total":{mem_swap_total},"swap_used":{mem_swap_used}}},
        "disk":{{"total":{disk_total},"used":{disk_used},"available":{},"drives":[{disks_json}]}},
        "temperatures":[{temps_json}],"temperature_c":{},
        "network":{{"rx_bytes":{network_rx},"tx_bytes":{network_tx}}},
        "uptime_seconds":{uptime},"app_uptime_seconds":{boot_elapsed}
    }}"#,
        quote(&hostname), quote(&os), quote(&read_kernel()), quote(&gpu_name), quote(&cpu_name),
        cpu_usage, cpu_now.cores, cpu_now.cores, cpu_freq, cores_json,
        disk_total.saturating_sub(disk_used),
        temperature.map(|v| format!("{:.1}", v)).unwrap_or_else(|| "null".to_string())
    )
}

fn read_cpu_snapshot() -> CpuSnapshot {
    let data = fs::read_to_string("/proc/stat").unwrap_or_default();
    let mut result = CpuSnapshot::default();
    for line in data.lines() {
        let mut words = line.split_whitespace();
        let label = words.next().unwrap_or("");
        if label == "cpu" || label.starts_with("cpu") {
            let values: Vec<u64> = words.filter_map(|v| v.parse().ok()).collect();
            if label == "cpu" {
                result.total = values.iter().sum();
                result.idle = values.get(3).copied().unwrap_or(0) + values.get(4).copied().unwrap_or(0);
            } else { result.cores += 1; }
        }
    }
    if result.cores == 0 { result.cores = thread::available_parallelism().map(|n| n.get()).unwrap_or(1); }
    result
}

fn read_core_usages(state: &AppState) -> Vec<f64> {
    let text = fs::read_to_string("/proc/stat").unwrap_or_default();
    let current: Vec<(u64, u64)> = text.lines()
        .filter(|line| line.starts_with("cpu") && line.as_bytes().get(3).map(|b| b.is_ascii_digit()).unwrap_or(false))
        .filter_map(|line| {
            let values: Vec<u64> = line.split_whitespace().skip(1).filter_map(|s| s.parse().ok()).collect();
            if values.is_empty() { None } else {
                let total = values.iter().sum();
                let idle = values.get(3).copied().unwrap_or(0) + values.get(4).copied().unwrap_or(0);
                Some((total, idle))
            }
        }).collect();
    let mut previous = state.previous_cores.lock().unwrap_or_else(|e| e.into_inner());
    let usages = current.iter().enumerate().map(|(index, &(total, idle))| {
        if let Some(&(old_total, old_idle)) = previous.as_ref().and_then(|v| v.get(index)) {
            let delta_total = total.saturating_sub(old_total);
            let delta_idle = idle.saturating_sub(old_idle);
            if delta_total > 0 { (100.0 * delta_total.saturating_sub(delta_idle) as f64 / delta_total as f64).clamp(0.0, 100.0) } else { 0.0 }
        } else { 0.0 }
    }).collect();
    *previous = Some(current);
    usages
}

fn read_memory() -> (u64, u64, u64, u64, u64) {
    let text = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let mut values = std::collections::HashMap::new();
    for line in text.lines() {
        if let Some((key, rest)) = line.split_once(':') {
            if let Some(value) = rest.split_whitespace().next().and_then(|v| v.parse::<u64>().ok()) { values.insert(key, value * 1024); }
        }
    }
    let total = *values.get("MemTotal").unwrap_or(&0);
    let available = *values.get("MemAvailable").or_else(|| values.get("MemFree")).unwrap_or(&0);
    let swap_total = *values.get("SwapTotal").unwrap_or(&0);
    let swap_free = *values.get("SwapFree").unwrap_or(&0);
    (total, total.saturating_sub(available), available, swap_total, swap_total.saturating_sub(swap_free))
}

fn read_disks() -> Vec<(String, u64, u64, u64, String)> {
    let output = Command::new("df").args(["-B1", "-P", "-x", "tmpfs", "-x", "devtmpfs"]).output();
    let text = match output { Ok(out) => String::from_utf8_lossy(&out.stdout).into_owned(), Err(_) => return Vec::new() };
    let mut result = Vec::new();
    for line in text.lines().skip(1) {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.len() < 6 { continue; }
        let total = fields[1].parse().unwrap_or(0);
        let used = fields[2].parse().unwrap_or(0);
        let available = fields[3].parse().unwrap_or(0);
        let mount = fields[5].to_string();
        if total == 0 || mount.starts_with("/dev") && mount != "/dev" { continue; }
        let name = fields[0].rsplit('/').next().unwrap_or(fields[0]).to_string();
        result.push((name, total, used, available, mount));
    }
    result.sort_by(|a, b| a.4.cmp(&b.4));
    result
}

fn read_temperatures() -> Vec<(String, f64)> {
    let mut result = Vec::new();
    for base in ["/sys/class/thermal", "/sys/class/hwmon"] {
        let entries = match fs::read_dir(base) { Ok(entries) => entries, Err(_) => continue };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if base.ends_with("hwmon") {
                let chip = fs::read_to_string(path.join("name")).unwrap_or_default().trim().to_string();
                for i in 1..=20 {
                    let input = path.join(format!("temp{}_input", i));
                    if let Ok(text) = fs::read_to_string(&input) {
                        if let Ok(raw) = text.trim().parse::<f64>() {
                            let label = fs::read_to_string(path.join(format!("temp{}_label", i))).unwrap_or_else(|_| format!("Sensor {i}"));
                            let value = raw / if raw > 1000.0 { 1000.0 } else { 1.0 };
                            if (-20.0..=150.0).contains(&value) { result.push((format!("{} · {}", if chip.is_empty() { &name } else { &chip }, label.trim()), value)); }
                        }
                    }
                }
            } else if name.starts_with("thermal_zone") {
                if let Ok(text) = fs::read_to_string(path.join("temp")) {
                    if let Ok(raw) = text.trim().parse::<f64>() {
                        let kind = fs::read_to_string(path.join("type")).unwrap_or_else(|_| name.clone());
                        let value = raw / if raw > 1000.0 { 1000.0 } else { 1.0 };
                        if (-20.0..=150.0).contains(&value) { result.push((kind.trim().to_string(), value)); }
                    }
                }
            }
        }
    }
    result.sort_by(|a, b| a.0.cmp(&b.0));
    result.dedup_by(|a, b| a.0 == b.0);
    result
}

fn read_network() -> (u64, u64) {
    let text = fs::read_to_string("/proc/net/dev").unwrap_or_default();
    let mut rx = 0u64; let mut tx = 0u64;
    for line in text.lines().skip(2) {
        if let Some((interface, stats)) = line.split_once(':') {
            if interface.trim() == "lo" { continue; }
            let values: Vec<u64> = stats.split_whitespace().filter_map(|v| v.parse().ok()).collect();
            rx = rx.saturating_add(values.first().copied().unwrap_or(0));
            tx = tx.saturating_add(values.get(8).copied().unwrap_or(0));
        }
    }
    (rx, tx)
}

fn read_load() -> (f64, f64, f64) {
    let text = fs::read_to_string("/proc/loadavg").unwrap_or_default();
    let mut values = text.split_whitespace().filter_map(|v| v.parse().ok());
    (values.next().unwrap_or(0.0), values.next().unwrap_or(0.0), values.next().unwrap_or(0.0))
}
fn read_uptime() -> u64 { fs::read_to_string("/proc/uptime").ok().and_then(|s| s.split_whitespace().next()?.parse::<f64>().ok()).unwrap_or(0.0) as u64 }
fn read_hostname() -> String { fs::read_to_string("/etc/hostname").unwrap_or_else(|_| "This Mac".to_string()).trim().to_string() }
fn read_kernel() -> String { Command::new("uname").arg("-r").output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default() }
fn read_os() -> String {
    fs::read_to_string("/etc/os-release").ok().and_then(|s| s.lines().find(|l| l.starts_with("PRETTY_NAME=")).map(|l| l.trim_start_matches("PRETTY_NAME=").trim_matches('"').to_string())).unwrap_or_else(|| env::consts::OS.to_string())
}
fn read_cpu_name() -> String {
    fs::read_to_string("/proc/cpuinfo").ok().and_then(|s| s.lines().find(|l| l.starts_with("model name") || l.starts_with("Hardware")).and_then(|l| l.split_once(':').map(|(_, v)| v.trim().to_string()))).unwrap_or_else(|| "Processor information unavailable".to_string())
}
fn read_gpu_name() -> String {
    if let Ok(output) = Command::new("lspci").output() {
        let text = String::from_utf8_lossy(&output.stdout);
        if let Some(line) = text.lines().find(|line| {
            let lower = line.to_ascii_lowercase();
            lower.contains("vga compatible controller") || lower.contains("3d controller") || lower.contains("display controller")
        }) {
            if let Some(description) = line.splitn(3, ':').nth(2) {
                return description.trim().to_string();
            }
        }
    }
    if let Ok(entries) = fs::read_dir("/sys/class/drm") {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.starts_with("card") || !name[4..].chars().all(|c| c.is_ascii_digit()) { continue; }
            let device = entry.path().join("device");
            let vendor = fs::read_to_string(device.join("vendor")).unwrap_or_default();
            let product = fs::read_to_string(device.join("device")).unwrap_or_default();
            if !vendor.trim().is_empty() && !product.trim().is_empty() {
                return format!("PCI device {} · {}", vendor.trim(), product.trim());
            }
        }
    }
    "GPU details unavailable".to_string()
}

fn read_cpu_frequency() -> u64 {
    fs::read_to_string("/sys/devices/system/cpu/cpu0/cpufreq/scaling_cur_freq").ok().and_then(|s| s.trim().parse::<u64>().ok()).map(|v| v / 1000)
        .or_else(|| fs::read_to_string("/proc/cpuinfo").ok().and_then(|s| s.lines().find(|l| l.starts_with("cpu MHz")).and_then(|l| l.split_once(':')?.1.trim().parse::<f64>().ok()).map(|v| v as u64))).unwrap_or(0)
}
fn quote(value: &str) -> String {
    let mut out = String::from("\"");
    for c in value.chars() {
        match c { '"' => out.push_str("\\\""), '\\' => out.push_str("\\\\"), '\n' => out.push_str("\\n"), '\r' => out.push_str("\\r"), '\t' => out.push_str("\\t"), c if c.is_control() => out.push(' '), c => out.push(c) }
    }
    out.push('"'); out
}
