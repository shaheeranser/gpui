"""Click inside the disposable KWin session using its advertised test input protocol."""

from pathlib import Path
import socket
import struct
import sys

POINTER = "org_kde_kwin_fake_input"


def words(*values):
    return struct.pack(f"={len(values)}I", *values)


def string(text):
    data = text.encode() + b"\0"
    return words(len(data)) + data + bytes(-len(data) % 4)


def send(stream, object_id, opcode, data=b""):
    stream.sendall(words(object_id, ((len(data) + 8) << 16) | opcode) + data)


def events(reader, callback):
    while header := reader.read(8):
        object_id, encoded = struct.unpack("=II", header)
        payload = reader.read((encoded >> 16) - 8)
        if object_id == callback:
            return
        if object_id == 1 and encoded & 65535 == 0:
            length, = struct.unpack_from("=I", payload, 8)
            raise RuntimeError(bytes(payload[12:12 + length - 1]).decode())
        yield object_id, encoded & 65535, payload
    raise RuntimeError("KWin closed the test input connection")


def main():
    state = Path(sys.argv[1])
    x, y = map(float, sys.argv[2:])
    with socket.socket(socket.AF_UNIX) as stream:
        stream.settimeout(3)
        stream.connect(f"{state}/runtime/gpui-menu-plasma")
        reader = stream.makefile("rb")
        send(stream, 1, 1, words(2))
        send(stream, 1, 0, words(3))
        pointer = None
        for object_id, opcode, payload in events(reader, 3):
            if object_id == 2 and opcode == 0:
                name, length = struct.unpack_from("=II", payload)
                interface = payload[8:8 + length - 1].decode()
                if interface == POINTER:
                    version, = struct.unpack_from("=I", payload, 8 + (length + 3) // 4 * 4)
                    pointer = (name, version)
        if pointer is None or pointer[1] < 3:
            raise RuntimeError("The private KWin session did not offer absolute test input")
        send(stream, 2, 0, words(pointer[0]) + string(POINTER) + words(3, 4))
        send(stream, 4, 0, string("GPUI menu fixture") + string("Exercise the Plasma test panel"))
        send(stream, 4, 9, struct.pack("=ii", round(x * 256), round(y * 256)))
        send(stream, 4, 2, words(0x110, 1))  # BTN_LEFT and pressed
        send(stream, 4, 2, words(0x110, 0))
        send(stream, 1, 0, words(5))
        list(events(reader, 5))


if __name__ == "__main__":
    main()
