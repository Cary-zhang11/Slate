import json
import socket
import sys
import time
from pathlib import Path

port = int(sys.argv[1])
output = Path(sys.argv[2])
duration = float(sys.argv[3]) if len(sys.argv) > 3 else 3.0

server = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
server.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
server.bind(("127.0.0.1", port))
server.listen(1)
server.settimeout(10)

accepted = False
started = time.monotonic()
total = 0
first_bytes = b""
chunks = 0
try:
    conn, address = server.accept()
    accepted = True
    conn.settimeout(1.0)
    while time.monotonic() - started < duration:
        try:
            data = conn.recv(65536)
        except socket.timeout:
            continue
        if not data:
            break
        if chunks == 0:
            first_bytes = data[:32]
        chunks += 1
        total += len(data)
    conn.close()
except socket.timeout:
    pass
finally:
    server.close()

report = {
    "accepted": accepted,
    "port": port,
    "durationSeconds": duration,
    "bytes": total,
    "chunks": chunks,
    "firstBytesHex": first_bytes.hex(),
}
output.write_text(json.dumps(report, indent=2), encoding="utf-8")
print(json.dumps(report))
