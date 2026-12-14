import sys, time, usb.core, usb.util

CPUCS = 0x7F92


def find_any():
    # 0547:2131 after a bus reset once gbboot has cleared RENUM
    return usb.core.find(idVendor=0x0548, idProduct=0x1005) or usb.core.find(idVendor=0x0547, idProduct=0x2131)


def find():
    dev = find_any()
    if dev is None:
        raise SystemExit('EZ-Writer not found')
    return dev


def a0_write(dev, addr, data):
    for off in range(0, len(data), 64):
        chunk = bytes(data[off:off + 64])
        dev.ctrl_transfer(0x40, 0xA0, addr + off, 0, chunk, timeout=2000)


def a0_read(dev, addr, n):
    out = b''
    while len(out) < n:
        out += bytes(dev.ctrl_transfer(0xC0, 0xA0, addr + len(out), 0, min(64, n - len(out)), timeout=2000))
    return out[:n]


def load_ihx(path):
    img = {}
    for l in open(path):
        l = l.strip()
        if not l.startswith(':'):
            continue
        n = int(l[1:3], 16)
        a = int(l[3:7], 16)
        t = int(l[7:9], 16)
        if t == 0:
            for i in range(n):
                img[a + i] = int(l[9 + 2 * i:11 + 2 * i], 16)
    lo, hi = min(img), max(img) + 1
    return lo, bytes(img.get(a, 0) for a in range(lo, hi))


def run(ihx, prefill=None, marker=None, wait=0.4):
    dev = find()
    lo, code = load_ihx(ihx)
    a0_write(dev, CPUCS, b'\x01')
    if prefill:
        for addr, n, val in prefill:
            a0_write(dev, addr, bytes([val]) * n)
    if marker is not None:
        a0_write(dev, marker, b'\x00')
    a0_write(dev, lo, code)
    a0_write(dev, CPUCS, b'\x00')
    time.sleep(wait)
    return dev
