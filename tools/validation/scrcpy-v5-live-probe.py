import json
import socket
import subprocess
import sys
import time
from pathlib import Path

serial = sys.argv[1]
port = int(sys.argv[2])
scid = sys.argv[3]
output = Path(sys.argv[4])
duration = float(sys.argv[5]) if len(sys.argv) > 5 else 6.0
local_server = (
    sys.argv[6]
    if len(sys.argv) > 6
    else r"D:\Slate\evidence\local\scrcpy-v5.0.1\unpacked\scrcpy-win64-v5.0.1\scrcpy-server"
)
socket_name = f"scrcpy_{scid}"
remote_jar = f"/data/local/tmp/scrcpy-v5-{scid}.jar"

server_options = (
    f"CLASSPATH={remote_jar} app_process / "
    f"com.genymobile.scrcpy.Server 5.0.1 scid={scid} log_level=debug "
    f"video=true audio=false control=false send_device_meta=true "
    f"send_frame_meta=true send_stream_meta=true"
)


def adb(*args):
    return subprocess.run(
        ["adb", "-s", serial, *args],
        text=True,
        capture_output=True,
        check=False,
    )


listener = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
listener.bind(("127.0.0.1", port))
listener.listen(8)
listener.settimeout(15)

reverse_list_before = adb("reverse", "--list").stdout
push = adb("push", local_server, remote_jar)
adb("reverse", "--remove", f"localabstract:{socket_name}")
reverse = adb("reverse", f"localabstract:{socket_name}", f"tcp:{port}")

server = subprocess.Popen(
    ["adb", "-s", serial, "shell", server_options],
    stdout=subprocess.PIPE,
    stderr=subprocess.STDOUT,
    text=True,
)

conn = None
accept_error = None
try:
    conn, _ = listener.accept()
except socket.timeout as error:
    accept_error = str(error)

total = 0
chunks = 0
prefix_size = 512
prefix = bytearray()
if conn is not None:
    conn.settimeout(0.5)
    deadline = time.monotonic() + duration
    while time.monotonic() < deadline:
        try:
            data = conn.recv(65536)
        except socket.timeout:
            continue
        if not data:
            break
        if len(prefix) < prefix_size:
            prefix.extend(data[: prefix_size - len(prefix)])
        chunks += 1
        total += len(data)

if conn is not None:
    conn.close()
listener.close()

try:
    server_output, _ = server.communicate(timeout=5)
except subprocess.TimeoutExpired:
    server.kill()
    server_output, _ = server.communicate()

reverse_list_after = adb("reverse", "--list").stdout
adb("reverse", "--remove", f"localabstract:{socket_name}")
remove_remote_jar = adb("shell", f"rm -f {remote_jar}")

report = {
    "serial": serial,
    "port": port,
    "scid": scid,
    "socketName": socket_name,
    "remoteJar": remote_jar,
    "pushExitCode": push.returncode,
    "pushOutput": push.stdout,
    "pushStderr": push.stderr,
    "reverseCommand": f"adb -s {serial} reverse localabstract:{socket_name} tcp:{port}",
    "reverseExitCode": reverse.returncode,
    "reverseStderr": reverse.stderr,
    "reverseListBefore": reverse_list_before,
    "reverseListAfter": reverse_list_after,
    "accepted": conn is not None,
    "acceptError": accept_error,
    "bytes": total,
    "chunks": chunks,
    "prefixBytesHex": bytes(prefix).hex(),
    "serverExitCode": server.returncode,
    "serverOutput": server_output,
    "status": "video-bytes-received" if total > 0 else "no-video-bytes",
}

output.write_text(json.dumps(report, indent=2), encoding="utf-8")
print(json.dumps(report))
