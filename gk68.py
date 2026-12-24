"""Linux wired Skyloong inspection. No configuration setters."""
import argparse
import ctypes as c
import json
import os
import time
from pathlib import Path

DESCRIPTOR = bytes.fromhex("06ffff0902a10109021580257f95407508b102c0")
IDENTITY = bytes.fromhex("00 8f 00 00 00 00 00 00 70") + bytes(56)


def candidates(root=Path("/sys/class/hidraw")):
    for entry in root.glob("hidraw*"):
        device = (entry / "device").resolve()
        interface = device.parent
        usb = interface.parent
        if not (interface / "bInterfaceNumber").exists():
            continue
        if (interface / "bInterfaceNumber").read_text().strip() != "02":
            continue
        expected = {"idVendor": "3151", "idProduct": "5030", "product": "Skyloong Gaming Keyboard"}
        if not all((usb / k).is_file() and (usb / k).read_text().strip() == v
                   for k, v in expected.items()):
            continue
        if (device / "report_descriptor").read_bytes() == DESCRIPTOR:
            yield Path("/dev") / entry.name, device


def parse_identity(data):
    if len(data) != 65 or data[:2] != b"\x00\x8f":
        raise ValueError("Invalid identity report length, ID or opcode")
    model = int.from_bytes(data[2:6], "little")
    if model in (0, 0xffffffff):
        raise ValueError("Missing model ID")
    return dict(model_id=model, usb_version=int.from_bytes(data[8:10], "little"),
                identity_payload=data[1:].hex())


def queries():
    yield "profile", (0x84,)
    yield "rgb", (0x87,)
    for layer in range(4):
        for bank in range(4):
            for page in range(8):
                yield f"layer{layer}_bank{bank}", (0x8a, layer, 255, page, bank)
    for os_id, name in enumerate(("win", "mac")):
        for page in range(8):
            yield f"fn_{name}", (0x90, os_id, 0, 255, page)


def encode(fields):
    header = bytes(fields).ljust(7, b"\0")
    return bytes(1) + header + bytes([255 - sum(header) % 256]) + bytes(56)


def capture(exchange):
    identity = parse_identity(exchange(IDENTITY))
    if (identity["model_id"], identity["usb_version"]) != (2967, 0x405):
        raise ValueError("Unverified model or revision")
    reports = {}
    for name, fields in queries():
        frame = exchange(encode(fields))
        if len(frame) != 65 or frame[0] != 0:
            raise ValueError(f"Invalid report for {name}")
        if name in ("profile", "rgb") and frame[1] != fields[0]:
            raise ValueError(f"Unexpected {name} reply")
        if name == "profile" and frame[2] > 3:
            raise ValueError("Unexpected profile")
        reports.setdefault(name, []).append(frame[1:].hex())
    for name, pages in reports.items():
        if len(pages) == 8:
            raw = bytes.fromhex("".join(pages))
            if len(set(pages)) == 1 and (any(raw) or name.endswith("_bank0") or name.startswith("fn_")):
                raise ValueError(f"Suspicious matrix for {name}")
    return dict(identity=identity, reports=reports)


def snapshot(exchange):
    first = capture(exchange)
    if first != capture(exchange):
        raise ValueError("Read passes disagree")
    return first


def inspect_device(path, device, backup):
    lib = c.CDLL("libhidapi-hidraw.so.0")
    lib.hid_open_path.argtypes = [c.c_char_p]
    lib.hid_open_path.restype = c.c_void_p
    lib.hid_close.argtypes = [c.c_void_p]
    lib.hid_close.restype = None
    for fn in (lib.hid_send_feature_report, lib.hid_get_feature_report):
        fn.argtypes = [c.c_void_p, c.c_void_p, c.c_size_t]
        fn.restype = c.c_int
    handle = lib.hid_open_path(os.fsencode(path))
    if not handle:
        raise OSError(f"Cannot open {path}, check uaccess")
    try:
        if (path, device) not in candidates():
            raise OSError("Device changed during open")
        def exchange(packet):
            request = c.create_string_buffer(packet, 65)
            time.sleep(0.01)
            if lib.hid_send_feature_report(handle, request, 65) != 65:
                raise OSError("Feature request failed")
            time.sleep(0.01)
            reply = c.create_string_buffer(65)
            if lib.hid_get_feature_report(handle, reply, 65) != 65:
                raise OSError("Incomplete feature reply")
            return reply.raw

        return snapshot(exchange) if backup else parse_identity(exchange(IDENTITY))
    finally:
        lib.hid_close(handle)


def matrix(data):
    if len(data) != 512:
        raise ValueError("Expected exactly 512 raw matrix bytes")
    return {i // 4: data[i:i + 4].hex() for i in range(0, 512, 4)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("scan", help="sysfs only")
    commands.add_parser("identity", help="send only the wired 0x8f identity query")
    commands.add_parser("snapshot", help="partial two-pass raw export").add_argument("file", type=Path)
    commands.add_parser("matrix", help="offline inspection").add_argument("file", type=Path)
    args = parser.parse_args()
    if args.command == "matrix":
        result = matrix(args.file.read_bytes())
    else:
        found = list(candidates())
        if len(found) != 1:
            parser.error(f"Expected one matching configuration interface, found {len(found)}")
        path, device = found[0]
        result = dict(usb="3151:5030", interface=2, path=str(path),
                      accessible=os.access(path, os.R_OK | os.W_OK))
        if args.command == "identity":
            result.update(inspect_device(path, device, False))
        elif args.command == "snapshot":
            if args.file.exists():
                parser.error("Destination already exists")
            data = inspect_device(path, device, True)
            with os.fdopen(os.open(args.file, os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600), "w") as f:
                json.dump(data, f, indent=2)
            result["partial_snapshot"] = str(args.file)
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError) as exc:
        raise SystemExit(str(exc))
