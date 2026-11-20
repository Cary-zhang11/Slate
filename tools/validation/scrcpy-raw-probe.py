import json
import socket
import sys
import threading
import time
from pathlib import Path

port = int(sys.argv[1])
output = Path(sys.argv[2])
duration = float(sys.argv[3]) if len(sys.argv) > 3 else 4.0
expected_sockets = int(sys.argv[4]) if len(sys.argv) > 4 else 1

server = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
server.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
server.bind(("127.0.0.1", port))
server.listen(8)
server.settimeout(10)

results = []
accepted = 0


def read_socket(index, conn):
    conn.settimeout(0.5)
    total = 0
    chunks = 0
    first = b""
    deadline = time.monotonic() + duration
    while time.monotonic() < deadline:
        try:
            data = conn.recv(65536)
        except socket.timeout:
            continue
        if not data:
            break
        if chunks == 0:
            first = data[:64]
        chunks += 1
        total += len(data)
    try:
        conn.close()
    except OSError:
        pass
    results.append(
        {
            "index": index,
            "bytes": total,
            "chunks": chunks,
            "firstBytesHex": first.hex(),
        }
    )


deadline = time.monotonic() + 10
while accepted < expected_sockets and time.monotonic() < deadline:
    try:
        conn, _ = server.accept()
    except socket.timeout:
        break
    index = accepted
    accepted += 1
    threading.Thread(target=read_socket, args=(index, conn), daemon=True).start()

time.sleep(duration + 0.5)
server.close()
results.sort(key=lambda item: item["index"])
report = {
    "port": port,
    "durationSeconds": duration,
    "expectedSockets": expected_sockets,
    "acceptedSockets": len(results),
    "sockets": results,
}
output.write_text(json.dumps(report, indent=2), encoding="utf-8")
print(json.dumps(report))
