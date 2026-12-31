/* Windows-only, low-overhead Task Manager data provider for the Blood UI.
 * All ownership, state, layout and interaction live in Blood; this small Win32
 * adapter keeps the OS-specific ABI in one place. */
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <tlhelp32.h>
#include <psapi.h>
#include <iphlpapi.h>
#include <netioapi.h>
#include <winternl.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <wchar.h>

#define TM_MAX_PROCESSES 2048u
#define TM_MAX_HISTORY 4096u
#define TM_NAME_BYTES 64u

typedef struct TaskMonSnapshot {
    double cpu_percent;
    uint64_t memory_total;
    uint64_t memory_used;
    uint64_t memory_available;
    uint64_t disk_total;
    uint64_t disk_used;
    uint64_t network_rx;
    uint64_t network_tx;
    uint64_t uptime_seconds;
    uint32_t process_count;
    uint32_t thread_count;
    uint32_t logical_cpus;
    uint32_t cpu_mhz;
    double cpu_temperature_c;
    uint32_t temperature_available;
    uint32_t reserved;
    char computer_name[64];
    char os_name[96];
    char gpu_name[96];
} TaskMonSnapshot;

typedef struct TaskMonProcess {
    uint32_t pid;
    uint32_t parent_pid;
    uint32_t thread_count;
    uint32_t handle_count;
    uint64_t working_set;
    uint64_t private_bytes;
    double cpu_percent;
    uint32_t name_bytes;
    uint32_t reserved;
    uint8_t name[TM_NAME_BYTES];
} TaskMonProcess;

typedef struct ProcessCache {
    TaskMonProcess item;
    uint64_t cpu_100ns;
} ProcessCache;
typedef struct ProcessHistory {
    uint32_t pid;
    uint64_t cpu_100ns;
} ProcessHistory;

static ProcessCache g_processes[TM_MAX_PROCESSES];
static ProcessHistory g_history[TM_MAX_HISTORY];
static uint32_t g_process_count;
static uint32_t g_history_count;
static uint64_t g_last_sample_qpc;
static uint64_t g_last_idle;
static uint64_t g_last_kernel;
static uint64_t g_last_user;
static double g_cpu_percent;
static uint64_t g_rx_total;
static uint64_t g_tx_total;

static uint64_t filetime_value(FILETIME value) {
    ULARGE_INTEGER n;
    n.LowPart = value.dwLowDateTime;
    n.HighPart = value.dwHighDateTime;
    return n.QuadPart;
}

static void utf8_copy(char *out, size_t capacity, const wchar_t *source) {
    if (capacity == 0) return;
    out[0] = '\0';
    if (!source || !*source) return;
    int n = WideCharToMultiByte(CP_UTF8, 0, source, -1, out, (int)capacity, NULL, NULL);
    if (n <= 0) out[0] = '\0';
    out[capacity - 1] = '\0';
}

static void sample_cpu(void) {
    FILETIME idle_ft, kernel_ft, user_ft;
    LARGE_INTEGER qpc;
    if (!GetSystemTimes(&idle_ft, &kernel_ft, &user_ft) || !QueryPerformanceCounter(&qpc)) return;
    const uint64_t idle = filetime_value(idle_ft);
    const uint64_t kernel = filetime_value(kernel_ft);
    const uint64_t user = filetime_value(user_ft);
    const uint64_t now = (uint64_t)qpc.QuadPart;
    if (g_last_sample_qpc != 0) {
        const uint64_t idle_delta = idle >= g_last_idle ? idle - g_last_idle : 0;
        const uint64_t kernel_delta = kernel >= g_last_kernel ? kernel - g_last_kernel : 0;
        const uint64_t user_delta = user >= g_last_user ? user - g_last_user : 0;
        /* Kernel time includes idle time; subtract idle exactly once. */
        const uint64_t total = kernel_delta + user_delta;
        if (total > 0) {
            g_cpu_percent = (double)(total > idle_delta ? total - idle_delta : 0) * 100.0 / (double)total;
            if (g_cpu_percent < 0.0) g_cpu_percent = 0.0;
            if (g_cpu_percent > 100.0) g_cpu_percent = 100.0;
        }
    }
    g_last_sample_qpc = now;
    g_last_idle = idle;
    g_last_kernel = kernel;
    g_last_user = user;
}

static uint64_t previous_cpu(uint32_t pid) {
    for (uint32_t i = 0; i < g_history_count; ++i) if (g_history[i].pid == pid) return g_history[i].cpu_100ns;
    return 0;
}

static int compare_process_cpu(const void *a, const void *b) {
    const ProcessCache *pa = (const ProcessCache *)a;
    const ProcessCache *pb = (const ProcessCache *)b;
    if (pa->item.cpu_percent < pb->item.cpu_percent) return 1;
    if (pa->item.cpu_percent > pb->item.cpu_percent) return -1;
    if (pa->item.working_set < pb->item.working_set) return 1;
    if (pa->item.working_set > pb->item.working_set) return -1;
    return pa->item.pid < pb->item.pid ? -1 : pa->item.pid != pb->item.pid;
}

static void sample_processes(uint32_t logical_cpus) {
    HANDLE snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
    if (snapshot == INVALID_HANDLE_VALUE) return;
    ProcessCache next[TM_MAX_PROCESSES];
    uint32_t count = 0;
    uint32_t threads = 0;
    double elapsed_seconds = 0.0;
    LARGE_INTEGER frequency, now;
    if (g_last_sample_qpc && QueryPerformanceFrequency(&frequency) && QueryPerformanceCounter(&now) && frequency.QuadPart > 0) {
        elapsed_seconds = (double)((uint64_t)now.QuadPart - g_last_sample_qpc) / (double)frequency.QuadPart;
    }
    PROCESSENTRY32W entry;
    ZeroMemory(&entry, sizeof(entry));
    entry.dwSize = sizeof(entry);
    if (Process32FirstW(snapshot, &entry)) {
        do {
            if (count >= TM_MAX_PROCESSES) break;
            ProcessCache *p = &next[count];
            ZeroMemory(p, sizeof(*p));
            p->item.pid = entry.th32ProcessID;
            p->item.parent_pid = entry.th32ParentProcessID;
            p->item.thread_count = entry.cntThreads;
            threads += entry.cntThreads;
            utf8_copy((char *)p->item.name, sizeof(p->item.name), entry.szExeFile);
            p->item.name_bytes = (uint32_t)strlen((const char *)p->item.name);
            HANDLE process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ, FALSE, entry.th32ProcessID);
            if (process) {
                FILETIME create, exit_time, kernel, user;
                if (GetProcessTimes(process, &create, &exit_time, &kernel, &user)) {
                    p->cpu_100ns = filetime_value(kernel) + filetime_value(user);
                    uint64_t before = previous_cpu(p->item.pid);
                    if (elapsed_seconds > 0.001) {
                        p->item.cpu_percent = (double)(p->cpu_100ns >= before ? p->cpu_100ns - before : 0) / (elapsed_seconds * 10000000.0) * 100.0 / (double)(logical_cpus ? logical_cpus : 1u);
                        if (p->item.cpu_percent > 100.0) p->item.cpu_percent = 100.0;
                    }
                }
                PROCESS_MEMORY_COUNTERS_EX memory;
                ZeroMemory(&memory, sizeof(memory));
                memory.cb = sizeof(memory);
                if (GetProcessMemoryInfo(process, (PROCESS_MEMORY_COUNTERS *)&memory, sizeof(memory))) {
                    p->item.working_set = (uint64_t)memory.WorkingSetSize;
                    p->item.private_bytes = (uint64_t)memory.PrivateUsage;
                }
                CloseHandle(process);
            }
            ++count;
        } while (Process32NextW(snapshot, &entry));
    }
    CloseHandle(snapshot);
    /* Retain one prior sample by PID for the next process CPU delta. */
    g_history_count = count < TM_MAX_HISTORY ? count : TM_MAX_HISTORY;
    for (uint32_t i = 0; i < g_history_count; ++i) {
        g_history[i].pid = next[i].item.pid;
        g_history[i].cpu_100ns = next[i].cpu_100ns;
    }
    g_process_count = count;
    for (uint32_t i = 0; i < count; ++i) g_processes[i] = next[i];
    qsort(g_processes, g_process_count, sizeof(g_processes[0]), compare_process_cpu);
    /* A second sample is needed before CPU sorting is meaningful. */
    (void)logical_cpus;
    (void)threads;
}

static void sample_network(void) {
    PMIB_IF_TABLE2 table = NULL;
    if (GetIfTable2(&table) != NO_ERROR || !table) return;
    uint64_t rx = 0, tx = 0;
    for (ULONG i = 0; i < table->NumEntries; ++i) {
        MIB_IF_ROW2 *row = &table->Table[i];
        if (row->Type == IF_TYPE_SOFTWARE_LOOPBACK || row->OperStatus != IfOperStatusUp) continue;
        rx += row->InOctets;
        tx += row->OutOctets;
    }
    g_rx_total = rx;
    g_tx_total = tx;
    FreeMibTable(table);
}

static void sample_disk(TaskMonSnapshot *out) {
    wchar_t windows_dir[MAX_PATH];
    if (!GetWindowsDirectoryW(windows_dir, MAX_PATH) || wcslen(windows_dir) < 3) return;
    wchar_t root[4] = { windows_dir[0], L':', L'\\', L'\0' };
    ULARGE_INTEGER available, total, free_bytes;
    if (GetDiskFreeSpaceExW(root, &available, &total, &free_bytes)) {
        out->disk_total = total.QuadPart;
        out->disk_used = total.QuadPart >= free_bytes.QuadPart ? total.QuadPart - free_bytes.QuadPart : 0;
    }
}

static void read_os_name(char *out, size_t capacity) {
    RTL_OSVERSIONINFOW version;
    ZeroMemory(&version, sizeof(version));
    version.dwOSVersionInfoSize = sizeof(version);
    if (RtlGetVersion(&version) == 0) {
        _snprintf_s(out, capacity, _TRUNCATE, "Windows %lu.%lu (build %lu)", version.dwMajorVersion, version.dwMinorVersion, version.dwBuildNumber);
    } else {
        strncpy_s(out, capacity, "Windows", _TRUNCATE);
    }
}

static void read_gpu_name(char *out, size_t capacity) {
    DISPLAY_DEVICEW display;
    ZeroMemory(&display, sizeof(display));
    display.cb = sizeof(display);
    if (EnumDisplayDevicesW(NULL, 0, &display, 0)) utf8_copy(out, capacity, display.DeviceString);
    if (!out[0]) strncpy_s(out, capacity, "Graphics adapter unavailable", _TRUNCATE);
}

__declspec(dllexport) int32_t taskmon_sample(TaskMonSnapshot *out) {
    if (!out) return -1;
    ZeroMemory(out, sizeof(*out));
    SYSTEM_INFO info;
    GetNativeSystemInfo(&info);
    out->logical_cpus = info.dwNumberOfProcessors ? info.dwNumberOfProcessors : 1;
    /* Process deltas use the previous QPC baseline; collect them before advancing that baseline. */
    sample_processes(out->logical_cpus);
    sample_cpu();
    out->cpu_percent = g_cpu_percent;
    out->process_count = g_process_count;
    for (uint32_t i = 0; i < g_process_count; ++i) out->thread_count += g_processes[i].item.thread_count;

    MEMORYSTATUSEX memory;
    ZeroMemory(&memory, sizeof(memory));
    memory.dwLength = sizeof(memory);
    if (GlobalMemoryStatusEx(&memory)) {
        out->memory_total = memory.ullTotalPhys;
        out->memory_available = memory.ullAvailPhys;
        out->memory_used = memory.ullTotalPhys >= memory.ullAvailPhys ? memory.ullTotalPhys - memory.ullAvailPhys : 0;
    }
    sample_disk(out);
    sample_network();
    out->network_rx = g_rx_total;
    out->network_tx = g_tx_total;
    out->uptime_seconds = GetTickCount64() / 1000;

    wchar_t computer[MAX_COMPUTERNAME_LENGTH + 1];
    DWORD wide_len = MAX_COMPUTERNAME_LENGTH + 1;
    if (GetComputerNameW(computer, &wide_len)) utf8_copy(out->computer_name, sizeof(out->computer_name), computer);
    else strncpy_s(out->computer_name, sizeof(out->computer_name), "This PC", _TRUNCATE);
    read_os_name(out->os_name, sizeof(out->os_name));
    read_gpu_name(out->gpu_name, sizeof(out->gpu_name));
    /* Windows has no universal, permission-free CPU temperature API. Leave it unavailable;
       never substitute a fabricated value. A vendor/WMI provider can be added independently. */
    out->temperature_available = 0;
    out->cpu_temperature_c = 0.0;
    return 0;
}

__declspec(dllexport) uint32_t taskmon_process_count(void) { return g_process_count; }

__declspec(dllexport) int32_t taskmon_process_at(uint32_t index, TaskMonProcess *out) {
    if (!out || index >= g_process_count) return -1;
    *out = g_processes[index].item;
    return 0;
}

__declspec(dllexport) int32_t taskmon_end_process(uint32_t pid) {
    if (!pid || pid == GetCurrentProcessId()) return -1;
    HANDLE process = OpenProcess(PROCESS_TERMINATE | SYNCHRONIZE, FALSE, pid);
    if (!process) return (int32_t)GetLastError();
    BOOL ended = TerminateProcess(process, 1);
    DWORD error = ended ? ERROR_SUCCESS : GetLastError();
    CloseHandle(process);
    return ended ? 0 : (int32_t)error;
}
