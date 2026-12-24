// SPDX-License-Identifier: GPL-3.0-only
// yuos-memory-guard: macOS Jetsam-style user-session memory pressure protector.
//
// Keeps all of its own pages locked in physical RAM (mlockall) inside
// session.slice and monitors concrete numeric MiB watermarks of MemAvailable,
// SwapFree, and memory PSI. When available RAM drops below the fixed desktop
// safety floor, it immediately SIGKILLs a single process: an idle local model
// server first (it holds gigabytes and reloads by itself), then the heaviest
// build/compiler, then the heaviest app — never throttling healthy sibling apps
// via MemoryHigh and never touching the compositor, session infrastructure, or a
// model that the Model Broker keeps resident or is using.
// The shell tells the owner when an app was stopped.

#define _GNU_SOURCE
#include <ctype.h>
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <sys/un.h>
#include <time.h>
#include <unistd.h>

static volatile sig_atomic_t g_stop = 0;

static void handle_signal(int sig) {
    (void)sig;
    g_stop = 1;
}

struct mem_sample {
    uint64_t total_mib;
    uint64_t avail_mib;
    uint64_t swap_total_mib;
    uint64_t swap_free_mib;
    double   psi_full_avg10;
};

struct thresholds {
    uint64_t emerg_avail_mib;
    uint64_t press_avail_mib;
    uint64_t min_swap_free_mib;
};

struct victim {
    pid_t    pid;
    int      tier;
    int      subtier;
    uint64_t footprint_mib;
    char     comm[64];
};

#define TIER_APP          1
#define TIER_COMPILER     2
#define TIER_MODEL        3
#define MODEL_MIN_MIB     512
// The Model Broker gives this oom_score_adj to its idle on-demand models.
#define MODEL_IDLE_OOM_ADJ 500
#define MAX_PARENTS       8

static bool compute_thresholds(uint64_t total_mib, struct thresholds *out) {
    if (total_mib < 2048) {
        return false;
    }
    if (total_mib >= 12288) {
        out->emerg_avail_mib   = 1536;
        out->press_avail_mib   = 2560;
        out->min_swap_free_mib = 1024;
    } else if (total_mib >= 6144) {
        out->emerg_avail_mib   = 896;
        out->press_avail_mib   = 1536;
        out->min_swap_free_mib = 768;
    } else {
        out->emerg_avail_mib   = 512;
        out->press_avail_mib   = 896;
        out->min_swap_free_mib = 384;
    }
    return true;
}

static ssize_t read_fd_start(int fd, char *buf, size_t cap) {
    if (fd < 0 || cap < 2) {
        return -1;
    }
    ssize_t n = pread(fd, buf, cap - 1, 0);
    if (n <= 0) {
        return -1;
    }
    buf[n] = '\0';
    return n;
}

static ssize_t read_path_once(const char *path, char *buf, size_t cap) {
    int fd = open(path, O_RDONLY | O_CLOEXEC);
    if (fd < 0) {
        return -1;
    }
    ssize_t n = read(fd, buf, cap - 1);
    close(fd);
    if (n <= 0) {
        return -1;
    }
    buf[n] = '\0';
    return n;
}

static bool sample_memory(int meminfo_fd, int psi_fd, struct mem_sample *out) {
    char buf[4096];
    if (read_fd_start(meminfo_fd, buf, sizeof(buf)) < 0) {
        return false;
    }

    uint64_t total_kb = 0, avail_kb = 0, swap_total_kb = 0, swap_free_kb = 0;
    bool     got_total = false, got_avail = false;

    char *save = NULL;
    for (char *line = strtok_r(buf, "\n", &save); line != NULL; line = strtok_r(NULL, "\n", &save)) {
        unsigned long long val = 0;
        if (sscanf(line, "MemTotal: %llu kB", &val) == 1) {
            total_kb  = (uint64_t)val;
            got_total = true;
        } else if (sscanf(line, "MemAvailable: %llu kB", &val) == 1) {
            avail_kb  = (uint64_t)val;
            got_avail = true;
        } else if (sscanf(line, "SwapTotal: %llu kB", &val) == 1) {
            swap_total_kb = (uint64_t)val;
        } else if (sscanf(line, "SwapFree: %llu kB", &val) == 1) {
            swap_free_kb = (uint64_t)val;
        }
    }

    if (!got_total || !got_avail) {
        return false;
    }

    out->total_mib      = total_kb / 1024;
    out->avail_mib      = avail_kb / 1024;
    out->swap_total_mib = swap_total_kb / 1024;
    out->swap_free_mib  = swap_free_kb / 1024;
    out->psi_full_avg10 = 0.0;

    if (psi_fd >= 0 && read_fd_start(psi_fd, buf, sizeof(buf)) > 0) {
        char *full = strstr(buf, "full ");
        if (full != NULL) {
            char *avg10 = strstr(full, "avg10=");
            if (avg10 != NULL) {
                out->psi_full_avg10 = strtod(avg10 + 6, NULL);
            }
        }
    }
    return true;
}

static bool is_batch_compiler(const char *comm) {
    static const char *const BATCH_NAMES[] = {
        "rustc",     "cc1plus", "cc1",    "lto1",    "f951",    "ld",
        "ld.bfd",    "lld",     "rust-lld", "mold",  "collect2", "cargo",
        "ninja",     "cmake",   "javac",  "gradle",  "esbuild", "webpack",
        "turbopack", NULL,
    };
    for (size_t i = 0; BATCH_NAMES[i] != NULL; ++i) {
        if (strcmp(comm, BATCH_NAMES[i]) == 0) {
            return true;
        }
    }
    return false;
}

// Graphics memory is ordinary RAM on integrated GPUs, but no process counts it
// in its RSS.
static uint64_t gpu_memory_mib(long pid) {
    char path[320];
    snprintf(path, sizeof(path), "/proc/%ld/fdinfo", pid);
    DIR *dir = opendir(path);
    if (dir == NULL) {
        return 0;
    }
    unsigned long  clients[32];
    size_t         client_count = 0;
    uint64_t       total_kib    = 0;
    struct dirent *ent          = NULL;
    char           buf[4096];
    while ((ent = readdir(dir)) != NULL) {
        snprintf(path, sizeof(path), "/proc/%ld/fdinfo/%s", pid, ent->d_name);
        if (!isdigit((unsigned char)ent->d_name[0]) || read_path_once(path, buf, sizeof(buf)) <= 0) {
            continue;
        }
        const char *id = strstr(buf, "drm-client-id:");
        if (id == NULL) {
            continue;
        }
        // Duplicated descriptors report the same client again.
        unsigned long client = strtoul(id + strlen("drm-client-id:"), NULL, 10);
        size_t        seen   = 0;
        while (seen < client_count && clients[seen] != client) {
            ++seen;
        }
        if (seen < client_count || client_count == sizeof(clients) / sizeof(clients[0])) {
            continue;
        }
        clients[client_count++] = client;

        char *save = NULL;
        for (char *line = strtok_r(buf, "\n", &save); line != NULL; line = strtok_r(NULL, "\n", &save)) {
            unsigned long long value   = 0;
            char               unit[8] = {0};
            if (strncmp(line, "drm-resident-", 13) != 0 ||
                sscanf(line, "%*[^:]: %llu %7s", &value, unit) < 1) {
                continue;
            }
            total_kib += strcmp(unit, "MiB") == 0 ? value * 1024 : strcmp(unit, "KiB") == 0 ? value : value / 1024;
        }
    }
    closedir(dir);
    return total_kib / 1024;
}

static bool is_protected_cgroup(const char *cg) {
    return strstr(cg, "/compositor") != NULL ||
           strstr(cg, "/session.slice/") != NULL ||
           strstr(cg, "/yuos-login-") != NULL ||
           strstr(cg, "/init.scope") != NULL ||
           strstr(cg, "/system.slice/") != NULL;
}

static bool select_victim(uid_t my_uid, pid_t my_pid, struct victim *best) {
    DIR *proc_dir = opendir("/proc");
    if (proc_dir == NULL) {
        return false;
    }

    memset(best, 0, sizeof(*best));
    struct dirent *ent = NULL;
    char           path[128];
    char           buf[4096];

    while ((ent = readdir(proc_dir)) != NULL) {
        if (!isdigit((unsigned char)ent->d_name[0])) {
            continue;
        }
        char *end = NULL;
        long  pid = strtol(ent->d_name, &end, 10);
        if (end == NULL || *end != '\0' || pid <= 1 || (pid_t)pid == my_pid) {
            continue;
        }

        snprintf(path, sizeof(path), "/proc/%ld", pid);
        struct stat st;
        if (stat(path, &st) != 0 || st.st_uid != my_uid) {
            continue;
        }

        snprintf(path, sizeof(path), "/proc/%ld/oom_score_adj", pid);
        if (read_path_once(path, buf, sizeof(buf)) <= 0) {
            continue;
        }
        int oom_adj = atoi(buf);
        if (oom_adj < 0) {
            continue;
        }

        snprintf(path, sizeof(path), "/proc/%ld/cgroup", pid);
        if (read_path_once(path, buf, sizeof(buf)) <= 0 || is_protected_cgroup(buf)) {
            continue;
        }
        if (strstr(buf, "/yuos-model.service") != NULL && oom_adj < MODEL_IDLE_OOM_ADJ) {
            continue;
        }

        snprintf(path, sizeof(path), "/proc/%ld/status", pid);
        if (read_path_once(path, buf, sizeof(buf)) <= 0) {
            continue;
        }

        char     comm[64]  = {0};
        char     state     = '\0';
        uint64_t rss_kb    = 0;
        uint64_t swap_kb   = 0;
        char    *save_line = NULL;
        for (char *line = strtok_r(buf, "\n", &save_line); line != NULL; line = strtok_r(NULL, "\n", &save_line)) {
            unsigned long long v = 0;
            if (strncmp(line, "Name:\t", 6) == 0) {
                snprintf(comm, sizeof(comm), "%s", line + 6);
            } else if (strncmp(line, "State:\t", 7) == 0) {
                state = line[7];
            } else if (sscanf(line, "VmRSS: %llu kB", &v) == 1) {
                rss_kb = (uint64_t)v;
            } else if (sscanf(line, "VmSwap: %llu kB", &v) == 1) {
                swap_kb = (uint64_t)v;
            }
        }

        if (state == 'Z' || state == 'X' || comm[0] == '\0') {
            continue;
        }

        uint64_t footprint_mib = (rss_kb + swap_kb) / 1024 + gpu_memory_mib(pid);
        if (footprint_mib < 192) {
            continue;
        }

        int tier = is_batch_compiler(comm) ? TIER_COMPILER : TIER_APP;
        if (strcmp(comm, "llama-server") == 0) {
            if (footprint_mib < MODEL_MIN_MIB) {
                continue;
            }
            tier = TIER_MODEL;
        }
        int subtier = (oom_adj >= 100) ? 1 : 0;

        bool better = false;
        if (best->pid == 0) {
            better = true;
        } else if (tier != best->tier) {
            better = tier > best->tier;
        } else if (subtier != best->subtier) {
            better = subtier > best->subtier;
        } else if (footprint_mib > best->footprint_mib) {
            better = true;
        }

        if (better) {
            best->pid           = (pid_t)pid;
            best->tier          = tier;
            best->subtier       = subtier;
            best->footprint_mib = footprint_mib;
            snprintf(best->comm, sizeof(best->comm), "%s", comm);
        }
    }

    closedir(proc_dir);
    return best->pid > 0;
}

static void sleep_ms(long ms) {
    struct timespec ts;
    ts.tv_sec  = ms / 1000;
    ts.tv_nsec = (ms % 1000) * 1000000L;
    nanosleep(&ts, NULL);
}

// Writes the victim and its parents, so the shell can find the window it belongs to.
static void format_pids(const struct victim *v, char *out, size_t cap) {
    char   path[64];
    char   buf[4096];
    pid_t  pid  = v->pid;
    size_t used = 0;
    out[0]      = '\0';
    for (int i = 0; i < MAX_PARENTS && pid > 1; ++i) {
        int n = snprintf(out + used, cap - used, "%s%d", i ? "," : "", (int)pid);
        if (n <= 0 || (size_t)n >= cap - used) {
            out[used] = '\0';
            return;
        }
        used += (size_t)n;
        snprintf(path, sizeof(path), "/proc/%d/status", (int)pid);
        if (read_path_once(path, buf, sizeof(buf)) <= 0) {
            return;
        }
        const char *parent = strstr(buf, "\nPPid:\t");
        pid                = parent == NULL ? 0 : (pid_t)atoi(parent + 7);
    }
}

// Chromium shows its own "Aw, Snap!" page when one of its renderers goes away.
static bool is_chromium_renderer(pid_t pid) {
    char path[64];
    char buf[4096];
    snprintf(path, sizeof(path), "/proc/%d/cmdline", (int)pid);
    ssize_t n = read_path_once(path, buf, sizeof(buf));
    return n > 0 && memmem(buf, (size_t)n, "--type=renderer", 15) != NULL;
}

static void notify_shell_kill(const struct victim *v) {
    const char *rt = getenv("XDG_RUNTIME_DIR");
    char        fallback[64];
    if (rt == NULL || rt[0] == '\0') {
        snprintf(fallback, sizeof(fallback), "/run/user/%u", (unsigned)getuid());
        rt = fallback;
    }

    struct sockaddr_un addr;
    memset(&addr, 0, sizeof(addr));
    addr.sun_family = AF_UNIX;
    int n = snprintf(addr.sun_path, sizeof(addr.sun_path), "%s/yuos-anr-dialog.sock", rt);
    if (n <= 0 || (size_t)n >= sizeof(addr.sun_path)) {
        return;
    }

    int fd = socket(AF_UNIX, SOCK_STREAM | SOCK_NONBLOCK | SOCK_CLOEXEC, 0);
    if (fd < 0) {
        return;
    }
    if (connect(fd, (const struct sockaddr *)&addr, sizeof(addr)) == 0) {
        char safe_name[64];
        size_t j = 0;
        for (size_t i = 0; v->comm[i] != '\0' && j + 1 < sizeof(safe_name); ++i) {
            unsigned char c = (unsigned char)v->comm[i];
            if (c >= 0x20 && c != '"' && c != '\\') {
                safe_name[j++] = (char)c;
            }
        }
        safe_name[j] = '\0';

        char pids[128];
        format_pids(v, pids, sizeof(pids));
        char payload[320];
        int  len = snprintf(
            payload,
            sizeof(payload),
            "{\"event\":\"memory_kill\",\"name\":\"%s\",\"pids\":[%s],\"freed_mib\":%llu,\"recovers\":%s}\n",
            safe_name,
            pids,
            (unsigned long long)v->footprint_mib,
            is_chromium_renderer(v->pid) ? "true" : "false"
        );
        if (len > 0 && (size_t)len < sizeof(payload)) {
            ssize_t ignored = send(fd, payload, (size_t)len, MSG_NOSIGNAL | MSG_DONTWAIT);
            (void)ignored;
        }
    }
    close(fd);
}

static int run_self_test(void) {
    struct thresholds t;
    if (compute_thresholds(1024, &t)) {
        return 1;
    }
    if (!compute_thresholds(4096, &t) || t.emerg_avail_mib != 512 || t.press_avail_mib != 896) {
        return 2;
    }
    if (!compute_thresholds(8192, &t) || t.emerg_avail_mib != 896 || t.press_avail_mib != 1536) {
        return 3;
    }
    if (!compute_thresholds(16384, &t) || t.emerg_avail_mib != 1536 || t.press_avail_mib != 2560) {
        return 4;
    }
    if (!compute_thresholds(65536, &t) || t.emerg_avail_mib != 1536 || t.press_avail_mib != 2560) {
        return 5;
    }
    int mem_fd = open("/proc/meminfo", O_RDONLY | O_CLOEXEC);
    int psi_fd = open("/proc/pressure/memory", O_RDONLY | O_CLOEXEC);
    struct mem_sample s;
    bool ok = sample_memory(mem_fd, psi_fd, &s) && s.total_mib > 0;
    if (mem_fd >= 0) {
        close(mem_fd);
    }
    if (psi_fd >= 0) {
        close(psi_fd);
    }
    return ok ? 0 : 6;
}

int main(int argc, char **argv) {
    if (argc == 2 && strcmp(argv[1], "--self-test") == 0) {
        return run_self_test();
    }

    signal(SIGTERM, handle_signal);
    signal(SIGINT, handle_signal);
    signal(SIGPIPE, SIG_IGN);

    // Pin code and stack in physical RAM so swap pressure never stalls this guard.
    (void)mlockall(MCL_CURRENT | MCL_FUTURE);

    int meminfo_fd = open("/proc/meminfo", O_RDONLY | O_CLOEXEC);
    if (meminfo_fd < 0) {
        fprintf(stderr, "yuos-memory-guard: cannot open /proc/meminfo: %s\n", strerror(errno));
        return 1;
    }
    int psi_fd = open("/proc/pressure/memory", O_RDONLY | O_CLOEXEC);

    const uid_t my_uid = getuid();
    const pid_t my_pid = getpid();

    while (!g_stop) {
        struct mem_sample s;
        struct thresholds t;
        if (sample_memory(meminfo_fd, psi_fd, &s) && compute_thresholds(s.total_mib, &t)) {
            bool emergency = (s.avail_mib < t.emerg_avail_mib);
            bool pressured = (s.avail_mib < t.press_avail_mib) &&
                             (s.psi_full_avg10 >= 15.0 ||
                              (s.swap_total_mib > 0 && s.swap_free_mib < t.min_swap_free_mib));

            if (emergency || pressured) {
                struct victim v;
                if (select_victim(my_uid, my_pid, &v)) {
                    fprintf(
                        stderr,
                        "yuos-memory-guard: MemAvailable=%lluMiB SwapFree=%lluMiB PSI=%.1f -> killing %s (pid=%d, %lluMiB)\n",
                        (unsigned long long)s.avail_mib,
                        (unsigned long long)s.swap_free_mib,
                        s.psi_full_avg10,
                        v.comm,
                        (int)v.pid,
                        (unsigned long long)v.footprint_mib
                    );
                    if (v.tier != TIER_MODEL) {
                        // The shell names the app from its window, which goes away with it.
                        notify_shell_kill(&v);
                        sleep_ms(50);
                    }
                    if (kill(v.pid, SIGKILL) == 0) {
                        for (int i = 0; i < 24 && !g_stop; ++i) {
                            sleep_ms(25);
                            if (kill(v.pid, 0) != 0) {
                                break;
                            }
                        }
                    }
                }
            }
        }
        sleep_ms(200);
    }

    if (psi_fd >= 0) {
        close(psi_fd);
    }
    close(meminfo_fd);
    return 0;
}
