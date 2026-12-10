# Crash, Kernel, and OOM Diagnosis

Use for crashes, kernel/driver errors, freezes, unexpected reboots, OOM kills,
segmentation faults, GPU resets, or repeated restarts.

## Initial evidence

```json
{"command":"run","args":["--domain","crash","the application crashed or kernel reported an error"]}
```

Inspect:

- `coredumps`: recent crash records;
- `journal-errors`: high-priority service and application messages;
- `kernel-log`: recent kernel messages plus `kernel_release` and `tainted` (`fault_flags` vs normal out-of-tree/unsigned module flags);
- `kernel-errors`: current-boot `journal --kernel --priority 3` (catches early-boot driver/ACPI/GPU/OOM/Oops errors even if pushed out of the ring tail);
- `kernel-prev-boot-errors`: previous-boot `journal --kernel --boot -1 --priority 3` (essential after hard freezes, panics, or sudden reboots);
- `resources`: current memory and disk pressure.

## Correlation rules

Correlate by timestamp, executable, PID, unit, and user. Do not assume the
newest coredump belongs to the reported symptom.

1. **Kernel panic / BUG / Oops / Lockup / MCE**
   - Treat `kernel-panic`, `kernel-oops-bug`, `kernel-lockup`, `kernel-mce`,
     and `kernel-tainted-fault` as top-priority root causes.
   - If the machine rebooted after a freeze, inspect `kernel-prev-boot-errors`
     or query `yu_sysinfo` with `journal --kernel --boot -1 --lines 200` to read
     the full Call Trace right before shutdown.
   - Ignore benign taint bits (`out_of_tree_module`, `unsigned_module`,
     `staging_driver`) unless paired with fault flags (`kernel_oops_or_bug`,
     `machine_check_exception`, `bad_page`, `soft_lockup`, `kernel_warning`).
2. **GPU hang / driver / firmware errors**
   - Match the PCI/ACPI/USB device address in `kernel-errors` (`i915`/`xe`/`amdgpu`,
     `probe with driver ... failed`, `firmware`, `runtime PM`) and report the
     exact failing driver and error code.
3. **Kernel OOM message**
   - Identify the killed process and cgroup.
   - Check whether host memory or only a cgroup limit was exhausted.
4. **Segmentation fault plus coredump**
   - Treat the coredump as primary evidence.
   - Check recent package or library changes.
5. **No coredump**
   - The process may have been cleanly terminated, killed, sandboxed, or unable
     to write a dump.
6. **Repeated service exit**
   - Continue with the service playbook.
7. **I/O error near the crash**
   - Continue with the storage playbook before restarting write-heavy work.

## Backtraces

Use Crash Doctor when metadata indicates a matching dump:

```bash
yu app crash-doctor diagnose 60 20
yu app crash-doctor backtrace <boot-id>:<pid>:<timestamp-us>
```

The backtrace command returns the recorded `coredumpctl info` stack and, when
GDB and the core file are available, a constrained live stack. Restart only
after preserving this evidence. Repeated blind restarts can erase the state
needed to find the cause.
