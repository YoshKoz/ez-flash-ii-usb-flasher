import os
import sys, time, collections
import usb.core
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import gbrun
CMD, AH, DONE, BUF = 0x0300, 0x0301, 0x0305, 0x0800
dev = gbrun.find()

def tolerant(f):
    def w(*a):
        global dev
        for _ in range(8):
            try:
                return f(*a)
            except usb.core.USBError:
                time.sleep(0.5)
                d = usb.core.find(idVendor=0x0548, idProduct=0x1005)
                if d is not None:
                    dev = d
        raise SystemExit('usb keeps failing')
    return w

@tolerant
def rd(a, n): return gbrun.a0_read(dev, a, n)
@tolerant
def wr(a, d): return gbrun.a0_write(dev, a, d)

def send(cmd, a=0, b=0, c=0, d=0):
    for _ in range(8):
        wr(DONE, b'\x00'); wr(AH, bytes([a, b, c, d])); wr(CMD, bytes([cmd]))
        t0 = time.time()
        while time.time() - t0 < 0.6:
            if rd(DONE, 1)[0] == 0xA5:
                return
    raise SystemExit('cmd failed')

def bank(n):
    send(1, 0x20, 0x00, n & 0x7F, 0)
    out = b''
    for off in range(0, 0x4000, 0x1000):
        send(2, (0x4000 + off) >> 8, 0, 0x10, 0)
        out += rd(BUF, 0x1000)
    return out

def bank0():
    out = b''
    for off in range(0, 0x4000, 0x1000):
        send(2, off >> 8, 0, 0x10, 0)
        out += rd(BUF, 0x1000)
    return out

print('boot check: header logo ok =', bank0()[0x104:0x110] == bytes.fromhex('CEED6666CC0D000B03730083'))
for tag, fn in (('bank0', bank0), ('bank1', lambda: bank(1)), ('bank2', lambda: bank(2)), ('bank3', lambda: bank(3)), ('bank64', lambda: bank(64)), ('bank127', lambda: bank(127))):
    reads = [fn() for _ in range(4)]
    counts = [sum(1 for i in range(len(reads[0])) if reads[0][i] != r[i]) for r in reads[1:]]
    votes = [collections.Counter(r[i] for r in reads).most_common(1)[0][1] for i in range(len(reads[0]))]
    print('%-8s 4 reads: differing bytes vs read0: %s   bytes without 3-of-4 majority: %d' % (tag, counts, sum(1 for v in votes if v < 3)))
