import os
import sys, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import gbrun
CMD, AH, DONE, BOOT, BUF = 0x0300, 0x0301, 0x0305, 0x0310, 0x0800
dev = gbrun.run(os.path.join(os.path.dirname(os.path.abspath(__file__)), 'gbboot.ihx'), prefill=[(BOOT, 1, 0)], wait=0.4)

def blk(addr, n):
    for _ in range(6):
        gbrun.a0_write(dev, DONE, b'\x00')
        gbrun.a0_write(dev, AH, bytes([addr >> 8, addr & 0xFF, n >> 8, n & 0xFF]))
        gbrun.a0_write(dev, CMD, b'\x02')
        t0 = time.time()
        while time.time() - t0 < 0.5:
            if gbrun.a0_read(dev, DONE, 1)[0] == 0xA5:
                return gbrun.a0_read(dev, BUF, n)
    return None

print('boots at start:', gbrun.a0_read(dev, BOOT, 1)[0])
for a in (0x0000, 0x0100, 0x0134, 0x4000, 0x7FF0):
    d = blk(a, 16)
    print('0x%04X: %s' % (a, d.hex(' ') if d else 'no answer'))
for i in range(3):
    d = blk(0x0100, 16)
    print('retry %d 0x0100: %s' % (i, d.hex(' ') if d else 'no answer'))
print('boots at end:', gbrun.a0_read(dev, BOOT, 1)[0])
