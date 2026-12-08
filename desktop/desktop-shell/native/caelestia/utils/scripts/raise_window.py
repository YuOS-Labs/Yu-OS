"""Focus and raise an existing Hyprland window to the top z-order."""

import glob
import json
import os
import socket
import sys


def hypr_socket_path() -> str:
    runtime = os.environ.get("XDG_RUNTIME_DIR") or f"/run/user/{os.getuid()}"
    sig = os.environ.get("HYPRLAND_INSTANCE_SIGNATURE")
    if sig:
        candidate = os.path.join(runtime, "hypr", sig, ".socket.sock")
        if os.path.exists(candidate):
            return candidate
    matches = sorted(glob.glob(os.path.join(runtime, "hypr", "*", ".socket.sock")))
    return matches[0] if matches else ""


def ipc(sock_path: str, cmd: str) -> str:
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as sock:
        sock.settimeout(2.0)
        sock.connect(sock_path)
        sock.sendall(cmd.encode("utf-8"))
        sock.shutdown(socket.SHUT_WR)
        chunks = []
        while True:
            data = sock.recv(65536)
            if not data:
                break
            chunks.append(data)
        return b"".join(chunks).decode("utf-8", errors="replace")


def matches_candidate(value: str, candidates: set[str]) -> int:
    v = value.strip().lower()
    if not v:
        return 0
    if v in candidates:
        return 3
    for cand in candidates:
        if cand and (v.startswith(cand + ".") or cand.startswith(v + ".")):
            return 2
    return 0


def main() -> int:
    if len(sys.argv) < 2:
        return 0
    try:
        payload = json.loads(sys.argv[1])
    except ValueError:
        return 1

    raw_classes = payload.get("classes") or []
    title = str(payload.get("title") or "").strip().lower()
    candidates = {
        str(c).strip().lower().removesuffix(".desktop")
        for c in raw_classes
        if isinstance(c, str) and c.strip()
    }
    if not candidates and not title:
        return 0

    sock_path = hypr_socket_path()
    if not sock_path:
        return 0

    try:
        clients = json.loads(ipc(sock_path, "j/clients"))
    except Exception:
        return 0

    best = None
    best_key = None
    for client in clients:
        if not isinstance(client, dict) or not client.get("mapped", True):
            continue
        cls = str(client.get("class") or "")
        init_cls = str(client.get("initialClass") or "")
        w_title = str(client.get("title") or "").strip().lower()

        score = max(
            matches_candidate(cls, candidates),
            matches_candidate(init_cls, candidates),
        )
        if score == 0:
            continue

        title_match = 1 if (title and w_title == title) else 0
        ws_name = str((client.get("workspace") or {}).get("name") or "")
        not_min = 0 if ws_name == "special:minimized" else 1
        fh = client.get("focusHistoryID")
        recency = -int(fh) if isinstance(fh, int) and fh >= 0 else -999999
        key = (title_match, score, not_min, recency)
        if best_key is None or key > best_key:
            best_key = key
            best = client

    if not best or not best.get("address"):
        return 0

    addr = str(best["address"]).replace("'", "")
    lua = (
        f"local w = hl.get_window('address:{addr}'); "
        "if w then "
        "local ws = w.workspace; "
        "if ws and ws.addressable_name == 'special:minimized' then "
        "local cur = hl.get_active_workspace(); "
        "if cur then hl.dispatch(hl.dsp.window.move({ workspace = cur.id, follow = true, window = w })) end "
        "end; "
        "hl.dispatch(hl.dsp.focus({ window = w })); "
        "hl.dispatch(hl.dsp.window.alter_zorder({ mode = 'top', window = w })) "
        "end"
    )
    try:
        ipc(sock_path, f"eval {lua}")
    except Exception:
        pass
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
