#!/usr/bin/env python3
"""Serve one fixed snapshot document on the session bus, for widget tests.

Usage: fixture-daemon.py BUS_NAME DOCUMENT_FILE

Takes BUS_NAME on the bus in $DBUS_SESSION_BUS_ADDRESS and answers GetSnapshot
with the document. SIGUSR1 disconnects from the bus, which releases the name;
SIGTERM exits. Every "@TRAP_URL@" in the document becomes the URL of a
listener on 127.0.0.1 that keeps running until exit; each request it receives
is reported on stderr as "fixture-daemon: request: ...". The script implements
just enough of the D-Bus wire protocol for this, so it needs nothing beyond
Python.
"""

import os
import signal
import socket
import struct
import sys
import threading
from urllib.parse import unquote

OBJECT_PATH = "/io/github/opsdeck/OpsDeck1"
STATUS_INTERFACE = "io.github.opsdeck.OpsDeck1.Status"
METHOD_CALL, METHOD_RETURN, ERROR = 1, 2, 3
NO_REPLY_EXPECTED = 0x1
PATH, INTERFACE, MEMBER, ERROR_NAME, REPLY_SERIAL, DESTINATION, SENDER, SIGNATURE = range(1, 9)
FIELD_TYPES = {PATH: "o", INTERFACE: "s", MEMBER: "s", ERROR_NAME: "s",
               REPLY_SERIAL: "u", DESTINATION: "s", SENDER: "s", SIGNATURE: "g"}
DO_NOT_QUEUE = 0x4
PRIMARY_OWNER = 1


def report(text):
    print(f"fixture-daemon: {text}", file=sys.stderr, flush=True)


class Writer:
    def __init__(self):
        self.data = bytearray()

    def align(self, boundary):
        self.data += bytes(-len(self.data) % boundary)

    def byte(self, value):
        self.data.append(value)

    def uint32(self, value):
        self.align(4)
        self.data += struct.pack("<I", value)

    def string(self, value):
        encoded = value.encode()
        self.uint32(len(encoded))
        self.data += encoded + b"\0"

    def signature(self, value):
        self.byte(len(value))
        self.data += value.encode() + b"\0"


def encode(kind, serial, fields, signature="", body=b"", flags=0):
    header = Writer()
    header.data += struct.pack("<BBBBII", ord("l"), kind, flags, 1, len(body), serial)
    if signature:
        fields = {**fields, SIGNATURE: signature}
    length_at = len(header.data)
    header.uint32(0)
    start = len(header.data)
    for code, value in fields.items():
        header.align(8)
        header.byte(code)
        header.signature(FIELD_TYPES[code])
        if FIELD_TYPES[code] == "u":
            header.uint32(value)
        elif FIELD_TYPES[code] == "g":
            header.signature(value)
        else:
            header.string(value)
    struct.pack_into("<I", header.data, length_at, len(header.data) - start)
    header.align(8)
    return bytes(header.data) + body


class Message:
    def __init__(self, kind, flags, serial, fields, body):
        self.kind, self.flags, self.serial, self.fields, self.body = kind, flags, serial, fields, body


def read_exact(stream, size):
    data = stream.read(size)
    if len(data) != size:
        raise ConnectionError("the bus closed the connection")
    return data


def decode(stream):
    head = read_exact(stream, 16)
    order = {ord("l"): "<", ord("B"): ">"}[head[0]]
    kind, flags, _version, body_length, serial, fields_length = struct.unpack(order + "BBBIII", head[1:])
    padded = 16 + fields_length + (-(16 + fields_length) % 8)
    rest = read_exact(stream, padded - 16 + body_length)
    data = head + rest
    fields, offset = {}, 16
    while offset < 16 + fields_length:
        offset += -offset % 8
        code, signature_length = data[offset], data[offset + 1]
        type_code = data[offset + 2:offset + 2 + signature_length].decode()
        offset += 3 + signature_length
        if type_code in ("s", "o"):
            offset += -offset % 4
            (length,) = struct.unpack_from(order + "I", data, offset)
            fields[code] = data[offset + 4:offset + 4 + length].decode()
            offset += 5 + length
        elif type_code == "g":
            length = data[offset]
            fields[code] = data[offset + 1:offset + 1 + length].decode()
            offset += 2 + length
        elif type_code == "u":
            offset += -offset % 4
            (fields[code],) = struct.unpack_from(order + "I", data, offset)
            offset += 4
        else:
            raise ValueError(f"unexpected header field type {type_code!r}")
    return Message(kind, flags, serial, fields, (order, data[padded:]))


class Connection:
    def __init__(self, address):
        self.socket = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.socket.connect(address)
        self.stream = self.socket.makefile("rb")
        self.serial = 0
        uid = str(os.getuid()).encode().hex()
        self.socket.sendall(b"\0AUTH EXTERNAL " + uid.encode() + b"\r\n")
        answer = self.stream.readline()
        if not answer.startswith(b"OK "):
            raise ConnectionError(f"the bus refused authentication: {answer!r}")
        self.socket.sendall(b"BEGIN\r\n")

    def send(self, kind, fields, signature="", body=b"", flags=0):
        self.serial += 1
        self.socket.sendall(encode(kind, self.serial, fields, signature, body, flags))
        return self.serial

    def call_bus(self, member, signature="", body=b""):
        serial = self.send(METHOD_CALL, {PATH: "/org/freedesktop/DBus", INTERFACE: "org.freedesktop.DBus",
                                         MEMBER: member, DESTINATION: "org.freedesktop.DBus"}, signature, body)
        while True:
            message = decode(self.stream)
            if message.fields.get(REPLY_SERIAL) == serial:
                if message.kind == ERROR:
                    raise ConnectionError(f"{member} failed: {message.fields.get(ERROR_NAME)}")
                return message


def session_bus_path():
    address = os.environ.get("DBUS_SESSION_BUS_ADDRESS", "")
    for entry in address.split(";"):
        transport, _, options = entry.partition(":")
        values = dict(option.split("=", 1) for option in options.split(",") if "=" in option)
        if transport == "unix" and "path" in values:
            return unquote(values["path"])
        if transport == "unix" and "abstract" in values:
            return "\0" + unquote(values["abstract"])
    raise SystemExit("fixture-daemon: DBUS_SESSION_BUS_ADDRESS has no unix path")


class Release(Exception):
    pass


def release(*_):
    raise Release


def record(client):
    with client:
        client.settimeout(2)
        try:
            request = client.recv(1024).split(b"\r\n", 1)[0] or b"(nothing)"
        except OSError:
            request = b"(nothing)"
    report(f"request: {request.decode(errors='replace')}")


def start_trap():
    listener = socket.create_server(("127.0.0.1", 0))

    def serve():
        while True:
            try:
                client, _ = listener.accept()
            except OSError as error:
                report(f"trap: {error}")
                continue
            threading.Thread(target=record, args=(client,), daemon=True).start()

    threading.Thread(target=serve, daemon=True).start()
    return f"http://127.0.0.1:{listener.getsockname()[1]}/"


def serve_bus(connection, answer):
    while True:
        message = decode(connection.stream)
        if message.kind != METHOD_CALL or message.flags & NO_REPLY_EXPECTED:
            continue
        reply_to = {REPLY_SERIAL: message.serial, DESTINATION: message.fields[SENDER]}
        fields = message.fields
        if fields.get(PATH) == OBJECT_PATH and fields.get(MEMBER) == "GetSnapshot" \
                and fields.get(INTERFACE, STATUS_INTERFACE) == STATUS_INTERFACE:
            connection.send(METHOD_RETURN, reply_to, "s", answer)
        else:
            connection.send(ERROR, {**reply_to, ERROR_NAME: "org.freedesktop.DBus.Error.UnknownMethod"})


def main():
    if len(sys.argv) != 3:
        print(__doc__.strip(), file=sys.stderr)
        return 2
    bus_name, document_file = sys.argv[1:]
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(0))
    trap_url = start_trap()
    with open(document_file, encoding="utf-8") as source:
        document = source.read().replace("@TRAP_URL@", trap_url)
    connection = Connection(session_bus_path())
    connection.call_bus("Hello")
    request = Writer()
    request.string(bus_name)
    request.uint32(DO_NOT_QUEUE)
    reply = connection.call_bus("RequestName", "su", bytes(request.data))
    order, body = reply.body
    if struct.unpack_from(order + "I", body)[0] != PRIMARY_OWNER:
        report(f"{bus_name} is already taken")
        return 1
    report(f"serving {document_file} as {bus_name}, trap at {trap_url}")
    answer = Writer()
    answer.string(document)
    try:
        signal.signal(signal.SIGUSR1, release)
        serve_bus(connection, bytes(answer.data))
    except Release:
        signal.signal(signal.SIGUSR1, signal.SIG_IGN)
        connection.socket.shutdown(socket.SHUT_RDWR)
        report(f"released {bus_name}")
    while True:
        signal.pause()


if __name__ == "__main__":
    sys.exit(main())
