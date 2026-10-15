import os
import sys, time
import usb.core
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import gbrun

CMD, AH, DONE, BOOT, BUF = 0x0300, 0x0301, 0x0305, 0x0310, 0x0800
dev = gbrun.run(os.path.join(os.path.dirname(os.path.abspath(__file__)), 'gbboot.ihx'), prefill=[(BOOT, 1, 0)], wait=0.5)


def block(addr, n):
    for _ in range(8):
        gbrun.a0_write(dev, DONE, b'\x00')
        gbrun.a0_write(dev, AH, bytes([addr >> 8, addr & 0xFF, n >> 8, n & 0xFF]))
        gbrun.a0_write(dev, CMD, b'\x02')
        t0 = time.time()
        while time.time() - t0 < 0.6:
            if gbrun.a0_read(dev, DONE, 1)[0] == 0xA5:
                return gbrun.a0_read(dev, BUF, n)
    raise SystemExit('program not answering')


h = block(0x0100, 0x50)
print('raw 0x0100:', h[:16].hex(' '))
logo = h[4:16] == bytes.fromhex('CEED6666CC0D000B03730083')
print('logo ok   :', logo)
names = {0x00: 'ROM only', 0x01: 'MBC1', 0x02: 'MBC1+RAM', 0x03: 'MBC1+RAM+BATTERY', 0x05: 'MBC2', 0x06: 'MBC2+BATTERY',
         0x08: 'ROM+RAM', 0x09: 'ROM+RAM+BATTERY', 0x0B: 'MMM01', 0x0C: 'MMM01+RAM', 0x0D: 'MMM01+RAM+BATTERY',
         0x0F: 'MBC3+TIMER+BATTERY', 0x10: 'MBC3+TIMER+RAM+BATTERY', 0x11: 'MBC3', 0x12: 'MBC3+RAM', 0x13: 'MBC3+RAM+BATTERY',
         0x19: 'MBC5', 0x1A: 'MBC5+RAM', 0x1B: 'MBC5+RAM+BATTERY', 0x1C: 'MBC5+RUMBLE', 0x1D: 'MBC5+RUMBLE+RAM', 0x1E: 'MBC5+RUMBLE+RAM+BATTERY',
         0x20: 'MBC6', 0x22: 'MBC7+SENSOR+RUMBLE+RAM+BATTERY', 0xFC: 'POCKET CAMERA', 0xFD: 'BANDAI TAMA5', 0xFE: 'HuC3', 0xFF: 'HuC1+RAM+BATTERY'}
title = h[0x34:0x44].split(b'\0')[0].decode('ascii', 'replace')
chk = 0
for b in h[0x34:0x4D]:
    chk = (chk - b - 1) & 0xFF
ram = {0: '0', 1: '2 KB', 2: '8 KB', 3: '32 KB', 4: '128 KB', 5: '64 KB'}
print('title     : %r' % title)
print('CGB flag  : %02X   SGB flag: %02X' % (h[0x43], h[0x46]))
print('type      : %02X %s' % (h[0x47], names.get(h[0x47], '?')))
print('ROM size  : %02X -> %d KB (%d banks)' % (h[0x48], 32 << h[0x48], (32 << h[0x48]) // 16))
print('RAM size  : %02X -> %s' % (h[0x49], ram.get(h[0x49], '?')))
print('header chk: stored %02X computed %02X %s' % (h[0x4D], chk, 'OK' if chk == h[0x4D] else 'MISMATCH'))
