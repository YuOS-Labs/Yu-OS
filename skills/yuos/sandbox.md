# Sandboxed Execution

Use the `yu_sandbox` tool with `--isolated` — **not the shell** — to run any model-generated, user-supplied, or otherwise untrusted code. Without `--isolated` the command runs on the host with the user's full access. It is the only operation in this skill set that requires the dedicated tool; there is no `yu sandbox` CLI command.

## When to use

- Code you wrote during this turn that you have not verified
- Code or scripts the user pasted in
- Anything downloaded over the network
- Commands you would not run on the host directly

For trusted long-running processes, use the `yu_proc` tool (`spawn`) instead — it is not isolated but it tracks state.

## Tool shape

`yu_sandbox` exposes one command: `exec`. Call it like every other yu primitive proxy — a `command` field plus an `args` array of positional flags and the command to run.

```json
{
  "command": "exec",
  "args": [
    "--isolated",
    "--workspace", "/home/me/scratch",
    "--mem", "512M",
    "--cpu", "50",
    "--pids", "100",
    "--timeout", "300",
    "--", "python3", "script.py"
  ]
}
```

| Flag | Meaning |
|---|---|
| `--isolated` | Run in the sandbox: no network, and no host files but the workspace. |
| `--workspace <dir>` | The folder the command sees, read-only. Your home folder without its credential stores by default. |
| `--rw` | Let the command change files in the workspace. |
| `--mem <limit>` | Memory cap (e.g. `512M`, `1G`). OOM → exit code 137. |
| `--cpu <percent>` | CPU quota, e.g. `50` for 50%. |
| `--pids <max>` | Cap on processes inside the sandbox. |
| `--timeout <secs>` | Kill after N seconds → exit code 124. |
| `--` | Separator before the actual command. |

The result envelope is `{exit_code, stdout, stderr, isolated, network, ...}`. `isolated: false` means the call ran on the host as a plain subprocess; do not treat such a run as safe. A host that cannot isolate refuses the call.