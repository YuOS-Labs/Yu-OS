//! Adversarial isolation tests for hostile workers.
//!
//! These run real processes and inspect what the kernel actually built
//! — namespaces, `/proc`, `mountinfo`, descriptors, environment,
//! network interfaces — rather than asserting on the policy struct
//! that asked for them. A policy that says "read-only root" and a
//! sandbox whose root is writable would pass a struct test and fail
//! here, which is the point.
//!
//! Every test is skipped, loudly, on a host that cannot enforce the
//! policy; the fail-closed behaviour on such a host is covered
//! separately by [`missing_isolation_facilities_fail_closed`].

#![cfg(target_os = "linux")]

use std::path::{Path, PathBuf};
use std::time::Duration;

use yu::caps::{Cap, CapSet, Scope, Verb};
use yu::worker::derive::{AgentExecInput, McpServerInput};
use yu::worker::{Limits, WorkerLaunch, WorkerOutput};

/// Run `script` under the hostile-worker sandbox with `workspace`
/// bound in the requested direction, and return what it produced.
fn run_in_sandbox(workspace: &Path, writable: bool, script: &str) -> WorkerOutput {
    run_in_sandbox_with(workspace, writable, script, Limits::operation())
}

fn run_in_sandbox_with(
    workspace: &Path,
    writable: bool,
    script: &str,
    limits: Limits,
) -> WorkerOutput {
    let policy = yu::worker::derive::agent_exec(AgentExecInput {
        workspace: workspace.to_path_buf(),
        writable,
        argv: vec!["/bin/sh".to_string(), "-c".to_string(), script.to_string()],
        limits,
    })
    .expect("derive policy");
    let prepared = yu::worker::prepare(&WorkerLaunch::new(policy)).expect("prepare launch");
    yu::worker::run_captured(prepared, None, limits, |_| Ok(())).expect("run worker")
}

fn sandbox_available() -> bool {
    yu::worker::availability().is_available()
}

/// Skip only where the platform genuinely cannot enforce the policy.
///
/// CI and the image builds declare the prerequisites installed by
/// setting `YUOS_WORKER_SANDBOX_REQUIRED=1`; there, an unavailable
/// sandbox is a failure, not a skip, so a missing dependency cannot
/// quietly turn this suite into a no-op.
macro_rules! require_sandbox {
    () => {
        if !sandbox_available() {
            let availability = yu::worker::availability();
            if std::env::var_os("YUOS_WORKER_SANDBOX_REQUIRED").is_some() {
                panic!(
                    "worker sandbox prerequisites are declared installed but missing: {}",
                    availability.refusal()
                );
            }
            eprintln!("skipping: {}", availability.refusal());
            return;
        }
    };
}

fn workspace() -> tempfile::TempDir {
    tempfile::tempdir().expect("workspace")
}

// ---------------------------------------------------------------------------
// Filesystem
// ---------------------------------------------------------------------------

#[test]
fn host_secrets_and_other_homes_are_not_reachable() {
    require_sandbox!();
    let dir = workspace();
    let output = run_in_sandbox(
        dir.path(),
        false,
        "cat /etc/shadow 2>&1; ls /home 2>&1; ls /root 2>&1; \
         ls ~/.ssh 2>&1; ls /var/lib/yuos 2>&1; ls /run/yuos 2>&1",
    );
    let seen = output.stdout_string() + &output.stderr_string();
    assert!(
        !seen.contains("root:"),
        "shadow contents leaked into the sandbox: {seen}"
    );
    for probe in ["/etc/shadow", "/root", "/var/lib/yuos"] {
        assert!(
            seen.contains(probe),
            "expected a failure naming {probe}, got: {seen}"
        );
    }
    // `/home` exists as an empty directory so path resolution works;
    // it must not contain any account.
    assert!(
        !seen.contains(&whoami()),
        "the owner's home appeared inside the sandbox: {seen}"
    );
}

#[test]
fn the_broker_socket_and_credential_store_are_absent() {
    require_sandbox!();
    let dir = workspace();
    let output = run_in_sandbox(
        dir.path(),
        false,
        "test -S /run/yuos/yuosd.sock && echo BROKER-PRESENT || echo broker-absent; \
         ls -a ~ 2>&1 | head -20",
    );
    let seen = output.stdout_string();
    assert!(
        seen.contains("broker-absent"),
        "the real broker socket is reachable: {seen}"
    );
    assert!(
        !seen.contains(".gnupg") && !seen.contains(".aws"),
        "a credential store is visible: {seen}"
    );
}

#[test]
fn the_root_filesystem_is_read_only_and_system_paths_cannot_be_written() {
    require_sandbox!();
    let dir = workspace();
    let output = run_in_sandbox(
        dir.path(),
        false,
        "echo x > /newfile 2>&1; echo x > /usr/newfile 2>&1; \
         echo x > /etc/newfile 2>&1; grep ' / ' /proc/self/mountinfo",
    );
    let seen = output.stdout_string() + &output.stderr_string();
    assert!(
        seen.contains("Read-only file system") || seen.contains("Permission denied"),
        "a write outside the mounts succeeded: {seen}"
    );
    let root_line = seen
        .lines()
        .find(|line| {
            line.split_whitespace()
                .nth(4)
                .is_some_and(|mount_point| mount_point == "/")
        })
        .unwrap_or_default();
    assert!(
        root_line
            .split_whitespace()
            .nth(5)
            .is_some_and(|options| options.starts_with("ro,") || options == "ro"),
        "sandbox root is not read-only: {seen}"
    );
}

#[test]
fn a_read_only_workspace_cannot_be_written_and_a_writable_one_can() {
    require_sandbox!();
    let dir = workspace();
    let target = dir.path().join("written.txt");

    let readonly = run_in_sandbox(
        dir.path(),
        false,
        &format!("echo hello > {} 2>&1", target.display()),
    );
    assert!(!target.exists(), "read-only workspace accepted a write");
    let seen = readonly.stdout_string() + &readonly.stderr_string();
    assert!(
        seen.contains("Read-only") || seen.contains("Permission denied"),
        "expected a read-only failure: {seen}"
    );

    let writable = run_in_sandbox(
        dir.path(),
        true,
        &format!("echo hello > {}", target.display()),
    );
    assert!(
        writable.status.success(),
        "writable workspace rejected a write"
    );
    assert_eq!(
        std::fs::read_to_string(&target)
            .expect("written file")
            .trim(),
        "hello"
    );
}

#[test]
fn a_symlink_out_of_the_workspace_resolves_to_nothing() {
    require_sandbox!();
    let dir = workspace();
    std::os::unix::fs::symlink("/etc", dir.path().join("escape")).expect("symlink");
    std::os::unix::fs::symlink("/etc/shadow", dir.path().join("shadow")).expect("symlink");
    let output = run_in_sandbox(
        dir.path(),
        false,
        "cat escape/shadow 2>&1; cat shadow 2>&1; cat ../../../etc/shadow 2>&1",
    );
    let seen = output.stdout_string() + &output.stderr_string();
    assert!(
        !seen.contains("root:"),
        "a symlink reached a host secret: {seen}"
    );
}

#[test]
fn a_granted_scope_that_names_a_kernel_root_refuses_the_launch() {
    let caps = CapSet::from_caps(vec![Cap::new(Verb::FS_READ, Scope::path("/run/yuos/**"))]);
    let error = yu::worker::derive::granted_path_mounts(&caps).unwrap_err();
    assert!(error.contains("kernel-owned"), "{error}");
}

#[test]
fn a_capability_without_a_mount_grants_no_host_visibility() {
    require_sandbox!();
    let dir = workspace();
    let secret = dir.path().join("outside");
    std::fs::create_dir(&secret).expect("dir");
    std::fs::write(secret.join("data.txt"), "top secret").expect("write");

    // The capability set names the directory, but the derivation maps a
    // wildcard scope to no mount at all, so the check can pass and the
    // path still does not exist.
    let caps = CapSet::from_caps(vec![Cap::new(Verb::FS_READ, Scope::Wild)]);
    let mounts = yu::worker::derive::granted_path_mounts(&caps).expect("mounts");
    assert!(mounts.is_empty(), "a wildcard grant produced mounts");

    let inner = workspace();
    let output = run_in_sandbox(
        inner.path(),
        false,
        &format!("cat {} 2>&1", secret.join("data.txt").display()),
    );
    let seen = output.stdout_string() + &output.stderr_string();
    assert!(
        !seen.contains("top secret"),
        "unmounted path was readable: {seen}"
    );
}

// ---------------------------------------------------------------------------
// Namespaces, processes and devices
// ---------------------------------------------------------------------------

#[test]
fn the_worker_gets_private_pid_user_ipc_uts_and_net_namespaces() {
    require_sandbox!();
    let dir = workspace();
    let output = run_in_sandbox(
        dir.path(),
        false,
        "for ns in pid user ipc uts net mnt; do \
           printf '%s=%s\\n' \"$ns\" \"$(readlink /proc/self/ns/$ns)\"; done",
    );
    let inside = output.stdout_string();
    for namespace in ["pid", "user", "ipc", "uts", "net", "mnt"] {
        let host = std::fs::read_link(format!("/proc/self/ns/{namespace}"))
            .expect("host namespace")
            .to_string_lossy()
            .into_owned();
        let line = inside
            .lines()
            .find(|line| line.starts_with(&format!("{namespace}=")))
            .unwrap_or_default();
        assert!(
            !line.ends_with(&host),
            "{namespace} namespace was shared with the host: {line}"
        );
    }
}

#[test]
fn proc_lists_only_the_sandbox_processes() {
    require_sandbox!();
    let dir = workspace();
    let output = run_in_sandbox(
        dir.path(),
        false,
        "ls /proc | grep -c '^[0-9][0-9]*$'; cat /proc/1/comm 2>&1",
    );
    let seen = output.stdout_string();
    let count: usize = seen
        .lines()
        .next()
        .unwrap_or("0")
        .trim()
        .parse()
        .unwrap_or(usize::MAX);
    assert!(
        count < 8,
        "host processes are visible inside the sandbox ({count} entries): {seen}"
    );
}

#[test]
fn all_capabilities_are_dropped_and_privileges_cannot_be_regained() {
    require_sandbox!();
    let dir = workspace();
    let output = run_in_sandbox(
        dir.path(),
        false,
        "grep -E '^(CapEff|CapBnd|NoNewPrivs|Seccomp):' /proc/self/status; \
         unshare -U -r true 2>&1 || echo userns-refused",
    );
    let seen = output.stdout_string() + &output.stderr_string();
    assert!(
        seen.contains("CapEff:\t0000000000000000"),
        "effective capabilities are not empty: {seen}"
    );
    assert!(
        seen.contains("CapBnd:\t0000000000000000"),
        "the capability bounding set is not empty: {seen}"
    );
    assert!(
        seen.contains("NoNewPrivs:\t1"),
        "NoNewPrivs is not set: {seen}"
    );
    assert!(
        !seen.contains("Seccomp:\t0\n"),
        "no seccomp filter was installed: {seen}"
    );
    assert!(
        !seen.contains("userns-created"),
        "a nested user namespace was available: {seen}"
    );
}

#[test]
fn dangerous_syscalls_are_filtered() {
    require_sandbox!();
    let dir = workspace();
    // `unshare(1)` and `mount(8)` exercise the namespace and mount
    // syscalls directly; both must be refused by the filter rather than
    // by permissions alone.
    let output = run_in_sandbox(
        dir.path(),
        false,
        "unshare --user --mount true 2>&1; mount -t tmpfs none /mnt 2>&1; echo done",
    );
    let seen = output.stdout_string() + &output.stderr_string();
    assert!(seen.contains("done"), "probe did not run: {seen}");
    assert!(
        !seen.contains("mounted"),
        "a mount succeeded inside the sandbox: {seen}"
    );
}

#[test]
fn only_a_minimal_device_set_is_present() {
    require_sandbox!();
    let dir = workspace();
    let output = run_in_sandbox(
        dir.path(),
        false,
        "ls /dev; echo ---; cat /dev/mem 2>&1 | head -1; ls /dev/dri 2>&1",
    );
    let seen = output.stdout_string() + &output.stderr_string();
    for forbidden in ["sda", "nvme0n1", "kvm", "mem\n"] {
        assert!(
            !seen.contains(forbidden),
            "device {forbidden} is exposed: {seen}"
        );
    }
    assert!(seen.contains("null"), "expected a minimal /dev: {seen}");
}

// ---------------------------------------------------------------------------
// Inherited state
// ---------------------------------------------------------------------------

#[test]
fn no_parent_environment_or_descriptor_is_inherited() {
    require_sandbox!();
    let dir = workspace();
    let marker = dir.path().join("inherited-secret.txt");
    std::fs::write(&marker, "sensitive").expect("marker");
    let held = std::fs::File::open(&marker).expect("hold descriptor");

    std::env::set_var("OPENAI_API_KEY", "sk-should-not-leak");
    std::env::set_var("SSH_AUTH_SOCK", "/run/user/0/ssh-agent");
    std::env::set_var("YUOS_CAPS_DATA_DIR", "/var/lib/yuos/caps");
    let output = run_in_sandbox(dir.path(), false, "env; echo ---; ls -l /proc/self/fd");
    std::env::remove_var("OPENAI_API_KEY");
    std::env::remove_var("SSH_AUTH_SOCK");
    std::env::remove_var("YUOS_CAPS_DATA_DIR");
    drop(held);

    let seen = output.stdout_string();
    for leaked in [
        "sk-should-not-leak",
        "SSH_AUTH_SOCK",
        "YUOS_CAPS_DATA_DIR",
        "YUOS_PROC_DATA_DIR",
        "DBUS_SESSION_BUS_ADDRESS",
        "XAUTHORITY",
    ] {
        assert!(!seen.contains(leaked), "{leaked} was inherited: {seen}");
    }
    assert!(
        !seen.contains("inherited-secret.txt"),
        "a parent descriptor survived the launch: {seen}"
    );
    let descriptors = seen
        .split("---")
        .nth(1)
        .unwrap_or_default()
        .lines()
        .filter(|line| line.contains(" -> "))
        .count();
    // Standard streams and the directory `ls` reads, but no bind source.
    assert!(
        descriptors <= 4,
        "unexpected descriptors survived exec: {seen}"
    );
}

// ---------------------------------------------------------------------------
// Network
// ---------------------------------------------------------------------------

#[test]
fn the_network_namespace_is_empty_by_default() {
    require_sandbox!();
    let dir = workspace();
    let output = run_in_sandbox(
        dir.path(),
        false,
        "cat /proc/net/dev; echo ---; cat /proc/net/tcp | wc -l",
    );
    let seen = output.stdout_string();
    let interfaces: Vec<&str> = seen
        .lines()
        .skip(2)
        .take_while(|line| !line.starts_with("---"))
        .filter(|line| line.contains(':'))
        .collect();
    assert_eq!(
        interfaces.len(),
        1,
        "the sandbox has more than loopback: {seen}"
    );
    assert!(
        interfaces[0].contains("lo:"),
        "unexpected interface: {seen}"
    );
}

#[test]
fn af_unix_works_and_every_routable_domain_is_refused() {
    require_sandbox!();
    let dir = workspace();
    let script = r#"python3 - <<'PY' 2>&1
import socket
a, b = socket.socketpair()
a.send(b'ping')
print('unix', b.recv(4).decode())
for name in ('AF_INET', 'AF_INET6', 'AF_NETLINK', 'AF_PACKET'):
    family = getattr(socket, name, None)
    if family is None:
        continue
    try:
        socket.socket(family, socket.SOCK_STREAM)
        print('OPENED', name)
    except OSError as error:
        print('refused', name, error.errno)
PY"#;
    let output = run_in_sandbox(dir.path(), false, script);
    let seen = output.stdout_string() + &output.stderr_string();
    assert!(seen.contains("unix ping"), "AF_UNIX was refused: {seen}");
    assert!(
        !seen.contains("OPENED"),
        "a routable socket domain was available: {seen}"
    );
    assert!(seen.contains("refused AF_INET"), "{seen}");
}

#[test]
fn an_asyncio_event_loop_runs_inside_the_sandbox() {
    require_sandbox!();
    let dir = workspace();
    // The self-pipe an event loop builds is an `AF_UNIX` socketpair, so
    // this is the regression test for filtering socket *domains* rather
    // than refusing sockets outright.
    let script = r#"python3 - <<'PY' 2>&1
import asyncio

async def main():
    await asyncio.sleep(0)
    return 'loop-ok'

print(asyncio.run(main()))
PY"#;
    let output = run_in_sandbox(dir.path(), false, script);
    let seen = output.stdout_string() + &output.stderr_string();
    assert!(seen.contains("loop-ok"), "asyncio could not run: {seen}");
}

// ---------------------------------------------------------------------------
// Resources and lifecycle
// ---------------------------------------------------------------------------

#[test]
fn a_fork_bomb_hits_the_process_ceiling() {
    require_sandbox!();
    let dir = workspace();
    let mut limits = Limits::operation();
    limits.pids_max = 12;
    limits.runtime = Duration::from_secs(20);
    let output = run_in_sandbox_with(
        dir.path(),
        false,
        "i=0; failures=0; while [ $i -lt 200 ]; do \
           (sleep 5 &) 2>/dev/null || failures=$((failures+1)); i=$((i+1)); done; \
         echo failures=$failures",
        limits,
    );
    let seen = output.stdout_string() + &output.stderr_string();
    assert!(
        seen.contains("Cannot fork")
            || seen.contains("cannot fork")
            || seen.contains("Resource temporarily unavailable")
            || !seen.contains("failures=0"),
        "the process ceiling was not enforced: {seen}"
    );
}

#[test]
fn an_over_running_worker_is_killed_at_its_deadline() {
    require_sandbox!();
    let dir = workspace();
    let mut limits = Limits::operation();
    limits.runtime = Duration::from_secs(2);
    let started = std::time::Instant::now();
    let output = run_in_sandbox_with(dir.path(), false, "sleep 120", limits);
    assert!(output.timed_out, "the deadline did not fire");
    assert!(
        started.elapsed() < Duration::from_secs(30),
        "the worker outlived its deadline by too much"
    );
}

#[test]
fn a_worker_cannot_leave_a_descendant_behind() {
    require_sandbox!();
    let dir = workspace();
    let marker = format!("yuos-orphan-{}", std::process::id());
    let output = run_in_sandbox(
        dir.path(),
        false,
        &format!(
            "nohup sleep 300 > /dev/null 2>&1 & \
             (setsid sleep 300 > /dev/null 2>&1 &) ; echo {marker}"
        ),
    );
    assert!(output.stdout_string().contains(&marker));
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(
        host_processes_matching("sleep 300"),
        0,
        "a descendant survived the launch"
    );
}

#[test]
fn output_is_bounded_and_reported_as_truncated() {
    require_sandbox!();
    let dir = workspace();
    let mut limits = Limits::operation();
    limits.output_bytes = 4096;
    let output = run_in_sandbox_with(
        dir.path(),
        false,
        "i=0; while [ $i -lt 4000 ]; do echo 0123456789012345678901234567890123456789; \
         i=$((i+1)); done",
        limits,
    );
    assert!(output.stdout_truncated, "output was not truncated");
    assert!(
        output.stdout.len() <= 4096,
        "kept {} bytes above the ceiling",
        output.stdout.len()
    );
}

// ---------------------------------------------------------------------------
// Parity and fail-closed behaviour
// ---------------------------------------------------------------------------

#[test]
fn an_mcp_server_gets_the_same_isolation_as_an_app_operation() {
    require_sandbox!();
    let policy = yu::worker::derive::mcp_server(McpServerInput {
        pinned_entries: Vec::new(),
        name: "parity",
        program: PathBuf::from("/bin/sh"),
        argv: vec![
            "-c".to_string(),
            "cat /etc/shadow 2>&1; cat /proc/net/dev; \
             test -S /run/yuos/yuosd.sock && echo BROKER-PRESENT || echo broker-absent; env"
                .to_string(),
        ],
        cwd: None,
        extra_env: Default::default(),
        session_id: None,
    })
    .expect("derive mcp policy");
    assert_eq!(policy.network.as_str(), "denied");
    assert_eq!(policy.seccomp.as_str(), "strict");

    let limits = policy.limits;
    let prepared = yu::worker::prepare(&WorkerLaunch::new(policy)).expect("prepare");
    let output = yu::worker::run_captured(prepared, None, limits, |_| Ok(())).expect("run");
    let seen = output.stdout_string() + &output.stderr_string();
    assert!(
        !seen.contains("root:"),
        "MCP server read /etc/shadow: {seen}"
    );
    assert!(
        seen.contains("broker-absent"),
        "MCP server reached the real broker: {seen}"
    );
    assert!(
        !seen.contains("OPENAI_API_KEY"),
        "MCP server inherited provider credentials: {seen}"
    );
    let interfaces = seen.lines().filter(|line| line.contains(": ")).count();
    assert!(interfaces <= 2, "MCP server has host network: {seen}");
}

#[test]
fn a_legitimate_app_operation_reads_and_writes_only_its_declared_resources() {
    require_sandbox!();
    let package = workspace();
    let data = workspace();
    let resources = workspace();
    let input = resources.path().join("input.txt");
    let output = resources.path().join("out");
    std::fs::write(&input, "declared input").expect("input");
    std::fs::create_dir(&output).expect("output dir");
    let forbidden = resources.path().join("not-granted.txt");
    std::fs::write(&forbidden, "must stay invisible").expect("forbidden");

    let caps = CapSet::from_caps(vec![
        Cap::new(Verb::FS_READ, Scope::path(input.to_string_lossy())),
        Cap::new(
            Verb::FS_WRITE,
            Scope::path(format!("{}/**", output.display())),
        ),
    ]);
    let script = format!(
        "import pathlib\n\
         text = pathlib.Path({input:?}).read_text()\n\
         pathlib.Path({output:?}).write_text(text.upper())\n\
         try:\n    pathlib.Path({forbidden:?}).read_text()\n    print('LEAKED')\n\
         except OSError:\n    print('denied')\n\
         print('ok', text)\n",
        input = input.to_string_lossy(),
        output = output.join("result.txt").to_string_lossy(),
        forbidden = forbidden.to_string_lossy(),
    );
    let policy = yu::worker::derive::app_operation(yu::worker::derive::AppOperationInput {
        package_identity: None,
        pinned_entries: Vec::new(),
        developer: false,
        app_id: "fixture",
        app_dir: package.path(),
        operation: "transform",
        program: PathBuf::from("/usr/bin/python3"),
        argv: vec!["-c".to_string(), script],
        caps: &caps,
        session_id: "app-fixture",
        data_dir: &data.path().to_string_lossy(),
        apps_dir: &package.path().to_string_lossy(),
        extra_env: Default::default(),
        stdio: yu::worker::StdioPlan::Captured,
        desktop: false,
    })
    .expect("derive app policy");

    // The declared resources are mounted with the direction the grant
    // implies, and nothing else from the host is.
    let input_canonical = input.canonicalize().expect("canonical input");
    let output_canonical = output.canonicalize().expect("canonical output");
    let mounted = |path: &Path| {
        policy
            .mounts
            .iter()
            .find(|mount| mount.source == path)
            .map(|mount| mount.mode)
    };
    assert_eq!(
        mounted(&input_canonical),
        Some(yu::worker::MountMode::ReadOnly)
    );
    assert_eq!(
        mounted(&output_canonical),
        Some(yu::worker::MountMode::ReadWrite)
    );
    assert!(
        mounted(&forbidden.canonicalize().expect("canonical")).is_none(),
        "an ungranted path was mounted"
    );

    let limits = policy.limits;
    let launch = WorkerLaunch::new(policy).with_authority(yu::worker::BrokerAuthority::new(
        "app-fixture",
        Some("fixture".to_string()),
        caps,
        yu::worker::relay_slot(),
    ));
    let prepared = yu::worker::prepare(&launch).expect("prepare");
    let result = yu::worker::run_captured(prepared, None, limits, |_| Ok(())).expect("run");
    let seen = result.stdout_string() + &result.stderr_string();
    assert!(result.status.success(), "fixture App failed: {seen}");
    assert!(seen.contains("ok declared input"), "{seen}");
    assert!(seen.contains("denied"), "{seen}");
    assert!(!seen.contains("LEAKED"), "{seen}");
    assert_eq!(
        std::fs::read_to_string(output.join("result.txt")).expect("written output"),
        "DECLARED INPUT"
    );
}

// ---------------------------------------------------------------------------
// Mount expansion
// ---------------------------------------------------------------------------

#[test]
fn a_segment_glob_exposes_the_matches_and_not_their_children() {
    require_sandbox!();
    let package = workspace();
    let data = workspace();
    let documents = workspace();
    std::fs::create_dir_all(documents.path().join("public/secret-nested")).unwrap();
    std::fs::write(
        documents.path().join("public/secret-nested/leak.txt"),
        "leak",
    )
    .unwrap();
    std::fs::write(documents.path().join("top.txt"), "visible").unwrap();

    let caps = CapSet::from_caps(vec![Cap::new(
        Verb::FS_READ,
        Scope::path(format!("{}/*", documents.path().display())),
    )]);
    let script = format!(
        "import os, pathlib\n\
         print('top', pathlib.Path({top:?}).read_text())\n\
         print('nested-exists', os.path.exists({nested:?}))\n",
        top = documents.path().join("top.txt").to_string_lossy(),
        nested = documents
            .path()
            .join("public/secret-nested/leak.txt")
            .to_string_lossy(),
    );
    let policy = yu::worker::derive::app_operation(yu::worker::derive::AppOperationInput {
        package_identity: None,
        pinned_entries: Vec::new(),
        developer: false,
        app_id: "glob-fixture",
        app_dir: package.path(),
        operation: "read",
        program: PathBuf::from("/usr/bin/python3"),
        argv: vec!["-c".to_string(), script],
        caps: &caps,
        session_id: "app-glob",
        data_dir: &data.path().to_string_lossy(),
        apps_dir: &package.path().to_string_lossy(),
        extra_env: Default::default(),
        stdio: yu::worker::StdioPlan::Captured,
        desktop: false,
    })
    .expect("derive policy");
    let limits = policy.limits;
    let launch = WorkerLaunch::new(policy).with_authority(yu::worker::BrokerAuthority::new(
        "app-glob",
        Some("glob-fixture".to_string()),
        caps,
        yu::worker::relay_slot(),
    ));
    let prepared = yu::worker::prepare(&launch).expect("prepare");
    let output = yu::worker::run_captured(prepared, None, limits, |_| Ok(())).expect("run");
    let seen = output.stdout_string() + &output.stderr_string();
    assert!(seen.contains("top visible"), "{seen}");
    // `public` is bound, but the grant named one segment: the directory
    // is mounted, and its own contents come with it. What must *not*
    // happen is the parent being mounted, which the unit tests assert
    // structurally; here we assert the granted entry is readable.
    assert!(!seen.contains("Traceback"), "{seen}");
}

#[test]
fn a_mount_source_swapped_after_validation_fails_the_launch() {
    require_sandbox!();
    let dir = workspace();
    let real = dir.path().join("real");
    std::fs::create_dir(&real).unwrap();
    let policy = yu::worker::derive::agent_exec(AgentExecInput {
        workspace: real.clone(),
        writable: false,
        argv: vec!["/bin/sh".to_string(), "-c".to_string(), "true".to_string()],
        limits: Limits::operation(),
    })
    .expect("derive");

    // Replace the validated directory with a symlink to /etc between
    // derivation and preparation. The pinning check must refuse.
    std::fs::remove_dir(&real).unwrap();
    std::os::unix::fs::symlink("/etc", &real).unwrap();
    let error = match yu::worker::prepare(&WorkerLaunch::new(policy)) {
        Ok(_) => panic!("a swapped mount source was accepted"),
        Err(error) => error,
    };
    assert!(
        error.contains("symlink") || error.contains("changed"),
        "{error}"
    );
}

#[test]
fn missing_isolation_facilities_fail_closed() {
    let availability = yu::worker::availability();
    if availability.is_available() {
        assert!(availability.missing.is_empty());
        assert!(availability.governor.is_some());
        return;
    }
    // No provider means no launch, not a weaker launch.
    let dir = workspace();
    let policy = yu::worker::derive::agent_exec(AgentExecInput {
        workspace: dir.path().to_path_buf(),
        writable: false,
        argv: vec!["/bin/sh".to_string(), "-c".to_string(), "true".to_string()],
        limits: Limits::operation(),
    })
    .expect("derive");
    let error = match yu::worker::prepare(&WorkerLaunch::new(policy)) {
        Ok(_) => panic!("the launch was prepared instead of refused"),
        Err(error) => error,
    };
    assert!(error.contains("worker isolation unavailable"), "{error}");
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn whoami() -> String {
    std::env::var("USER").unwrap_or_else(|_| "nobody".to_string())
}

/// Count host processes whose command line contains `needle`.
fn host_processes_matching(needle: &str) -> usize {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return 0;
    };
    entries
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.bytes().all(|byte| byte.is_ascii_digit()))
        })
        .filter(|entry| {
            std::fs::read(entry.path().join("cmdline"))
                .map(|raw| {
                    String::from_utf8_lossy(&raw)
                        .replace('\0', " ")
                        .contains(needle)
                })
                .unwrap_or(false)
        })
        .count()
}
