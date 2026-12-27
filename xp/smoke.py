#!/usr/bin/env python
"""Converte ISOs sintéticas e confirma que a saída é igual à do iso2god-rs 1.8.0.

Uso: python xp/smoke.py iso2god.exe
Compatível com Python 3.4. Precisa de ~400 MB livres na pasta temporária.
"""
import hashlib
import os
import shutil
import struct
import subprocess
import sys
import tempfile

SECTOR = 2048
MB = 1 << 20


def entry(name, sector, size):
    data = struct.pack("<HHIIBB", 0, 0, sector, size, 0x20, len(name)) + name
    return data + b"\xff" * (-len(data) % 4)


def xex():
    b = bytearray(4096)
    b[:4] = b"XEX2"
    struct.pack_into(">I", b, 20, 1)
    struct.pack_into(">II", b, 24, 0x40006, 0x100)
    struct.pack_into(">IIIIBBBB", b, 0x100, 0x1234ABCD, 2, 1, 0x4D5307E6, 2, 3, 1, 2)
    return bytes(b)


def xbe():
    b = bytearray(8192)
    b[:4] = b"XBEH"
    struct.pack_into("<I", b, 0x104, 0x10000)
    struct.pack_into("<I", b, 0x118, 0x10178)
    struct.pack_into("<I", b, 0x180, 0x4D530004)
    return bytes(b)


def make_iso(path, base, exe_name, exe, big_size):
    table = entry(exe_name, 0x60, len(exe)) + entry(b"big.bin", 0x80, big_size)
    table += b"\xff" * (SECTOR - len(table))
    block = b"".join(hashlib.sha256(struct.pack("<I", i)).digest()
                     for i in range(MB // 32))
    with open(path, "wb") as f:
        f.seek(base + 0x20 * SECTOR)
        f.write(b"MICROSOFT*XBOX*MEDIA" + struct.pack("<II", 0x21, SECTOR))
        f.seek(base + 0x21 * SECTOR)
        f.write(table)
        f.seek(base + 0x60 * SECTOR)
        f.write(exe)
        f.seek(base + 0x80 * SECTOR)
        done = 0
        while done < big_size:
            chunk = (struct.pack("<I", done // MB) + block[4:])[:big_size - done]
            f.write(chunk)
            done += len(chunk)


def leave_leftovers(root):
    for folder, _, names in os.walk(root):
        for name in names:
            if name == "Data0000":
                with open(os.path.join(folder, "Data9999"), "wb") as f:
                    f.write(b"resto")
            elif not name.startswith("Data"):
                with open(os.path.join(folder, name), "ab") as f:
                    f.write(b"x" * 100)


def tree_hash(root):
    files = []
    for folder, _, names in os.walk(root):
        for name in names:
            path = os.path.join(folder, name)
            files.append((os.path.relpath(path, root).replace(os.sep, "/"), path))
    digest = hashlib.sha256()
    for relative, path in sorted(files):
        digest.update(relative.encode("ascii") + b"\0")
        digest.update(struct.pack("<Q", os.path.getsize(path)))
        with open(path, "rb") as f:
            for chunk in iter(lambda: f.read(MB), b""):
                digest.update(chunk)
    return digest.hexdigest()


CASES = [
    ("XEX, 2 partes", 0, b"Default.xex", xex, 175 * MB + 1234,
     "b58678f012519969b0605746dbdbddfd5cacb01a9da7e2dfa254954daa62b132"),
    ("XBE, XGD3", 0x2080000, b"default.xbe", xbe, 3 * MB + 5,
     "aff829c05ab887a79f07c16b97f19af477f37e03374242decb05c0c4fff24ba6"),
]


def main(exe):
    exe = os.path.abspath(exe)
    failed = 0
    for label, base, exe_name, exe_data, size, expected in CASES:
        work = tempfile.mkdtemp()
        try:
            iso = os.path.join(work, "teste.iso")
            # Acentos no destino: confirma o tratamento de caminhos Unicode.
            out = os.path.join(work, u"sa\u00edda")
            make_iso(iso, base, exe_name, exe_data(), size)
            subprocess.check_call([exe, iso, out])
            first = tree_hash(out)
            # Segunda passagem sobre a mesma pasta: tem de apagar restos antigos
            # e truncar o cabeçalho existente (funções substituídas em xp.rs).
            leave_leftovers(out)
            subprocess.check_call([exe, "-j", "2", iso, out])
            second = tree_hash(out)
            for run, got in (("1.a", first), ("2.a", second)):
                ok = got == expected
                failed += not ok
                print("%s: %s, %s passagem" % ("OK" if ok else "FALHOU", label, run))
                if not ok:
                    print("  obtido: " + got)
        finally:
            shutil.rmtree(work)
    return 1 if failed else 0


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    sys.exit(main(sys.argv[1]))
