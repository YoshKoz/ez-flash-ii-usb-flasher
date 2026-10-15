import os
import sys, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import gbrun
CMD, AH, DONE, BUF = 0x0300, 0x0301, 0x0305, 0x0800
dev = gbrun.find()

def blk(addr, n=32):
    for _ in range(8):
        gbrun.a0_write(dev, DONE, b'\x00')
        gbrun.a0_write(dev, AH, bytes([addr >> 8, addr & 0xFF, n >> 8, n & 0xFF]))
        gbrun.a0_write(dev, CMD, b'\x02')
        t0 = time.time()
        while time.time() - t0 < 0.6:
            if gbrun.a0_read(dev, DONE, 1)[0] == 0xA5:
                return gbrun.a0_read(dev, BUF, n)
    raise SystemExit('no answer')

base = blk(0x0000)
print('base 0x0000:', base[:16].hex(' '))
for k in range(0, 15):
    a = 1 << k
    d = blk(a)
    print('A%-2d high (0x%04X): %s  same as base: %s' % (k, a, d[:16].hex(' '), d == base))
for a in (0x0150, 0x0300, 0x1234, 0x2000, 0x3FFF - 31, 0x4000, 0x4100, 0x5000, 0x7000, 0x7FE0):
    d = blk(a)
    print('0x%04X: %s' % (a, d[:16].hex(' ')))
