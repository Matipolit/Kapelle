"""Stands in for a KWin that takes fake input: serves the Wayland socket it is handed
(`--wayland-fd N`), answers clients as far as `machine::server::input` needs, and writes each
request of the fake input to the file named first: its number and its arguments, one line each."""

import socket
import struct
import sys
import threading

log = open(sys.argv[1], "a", buffering=1)
listener = socket.socket(fileno=int(sys.argv[sys.argv.index("--wayland-fd") + 1]))
listener.setblocking(True)


def string(text):
    data = text.encode() + b"\0"
    return struct.pack("=I", len(data)) + data + b"\0" * (-len(data) % 4)


def serve(client):
    def send(target, event, args):
        client.sendall(struct.pack("=II", target, (8 + len(args)) << 16 | event) + args)

    fake, unread = None, b""
    while True:
        got = client.recv(65536)
        if not got:
            return
        unread += got
        while len(unread) >= 8:
            target, what = struct.unpack_from("=II", unread)
            size, request = what >> 16, what & 0xFFFF
            if len(unread) < size:
                break
            body, unread = unread[8:size], unread[size:]
            if (target, request) == (1, 1):
                send(2, 0, struct.pack("=I", 3) + string("org_kde_kwin_fake_input") + struct.pack("=I", 6))
            elif (target, request) == (1, 0):
                send(struct.unpack("=I", body)[0], 0, struct.pack("=I", 0))
            elif (target, request) == (2, 0):
                fake = struct.unpack_from("=I", body, len(body) - 4)[0]
            elif target == fake and request != 0:
                log.write(" ".join(map(str, (request, *struct.unpack(f"={len(body) // 4}i", body)))) + "\n")


while True:
    connection, _ = listener.accept()
    threading.Thread(target=serve, args=(connection,), daemon=True).start()
