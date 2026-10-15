import sys, os, time, hashlib, collections
import usb.core
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import gbrun

CMD, AH, DONE, BOOT, BUF = 0x0300, 0x0301, 0x0305, 0x0310, 0x0800
OUT = r'C:\Users\yoshi\gb-dumps\gb-camera'
os.makedirs(OUT, exist_ok=True)

dev = gbrun.run(os.path.join(os.path.dirname(os.path.abspath(__file__)), 'gbboot.ihx'), prefill=[(BOOT, 1, 0)], wait=0.4)
stats = {'retries': 0, 'reconnects': 0}


def reconnect():
    global dev
    for _ in range(40):
        time.sleep(0.25)
        d = usb.core.find(idVendor=0x0548, idProduct=0x1005)
        if d is not None:
            dev = d
            stats['reconnects'] += 1
            return
    raise SystemExit('writer did not come back')


def rd(addr, n):
    for _ in range(6):
        try:
            return gbrun.a0_read(dev, addr, n)
        except usb.core.USBError:
            reconnect()
    raise SystemExit('a0_read keeps failing')


def wr(addr, data):
    for _ in range(6):
        try:
            return gbrun.a0_write(dev, addr, data)
        except usb.core.USBError:
            reconnect()
    raise SystemExit('a0_write keeps failing')


def send(cmd, a=0, b=0, c=0, d=0):
    for attempt in range(8):
        wr(DONE, b'\x00')
        wr(AH, bytes([a, b, c, d]))
        wr(CMD, bytes([cmd]))
        t0 = time.time()
        while time.time() - t0 < 0.6:
            if rd(DONE, 1)[0] == 0xA5:
                return
        stats['retries'] += 1
    raise SystemExit('command %d kept failing' % cmd)


def write_reg(addr, val):
    assert addr < 0x8000, 'refusing to write into the SRAM window'
    send(1, addr >> 8, addr & 0xFF, val, 0)


def read_range(addr, length):
    out = b''
    while length:
        n = min(0x1000, length)
        send(2, addr >> 8, addr & 0xFF, n >> 8, n & 0xFF)
        out += rd(BUF, n)
        addr += n
        length -= n
    return out


hdr = read_range(0x0100, 0x50)
print('logo ok:', hdr[4:16] == bytes.fromhex('CEED6666CC0D000B03730083'))
title = hdr[0x34:0x44].split(b'\0')[0].decode('ascii', 'replace')
ctype, rom_code, ram_code = hdr[0x47], hdr[0x48], hdr[0x49]
print('title %r  type %02X  ROM code %02X (%d KB)  RAM code %02X' % (title, ctype, rom_code, 32 << rom_code, ram_code))
chk = 0
for b in hdr[0x34:0x4D]:
    chk = (chk - b - 1) & 0xFF
print('header checksum: stored %02X computed %02X  %s' % (hdr[0x4D], chk, 'OK' if chk == hdr[0x4D] else 'MISMATCH'), flush=True)
if ctype != 0xFC:
    raise SystemExit('cart type is not FC (Pocket Camera): stopping before any SRAM access')

banks = 16
write_reg(0x0000, 0x0A)
samples = []
for bank in (0, 1, 2):
    write_reg(0x4000, bank)
    blk = read_range(0xA000, 0x2000)
    c = collections.Counter(blk)
    samples.append((bank, blk))
    print('SRAM bank %d: distinct byte values %d, most common %02X x%d, head %s' % (bank, len(c), c.most_common(1)[0][0], c.most_common(1)[0][1], blk[:8].hex(' ')))
write_reg(0x0000, 0x00)
echo = all(len(set(b)) == 1 and b[0] == n for n, b in samples)
print('SRAM looks like a bank-number echo (cart not driving data):', echo)

if not echo:
    def read_sram():
        write_reg(0x0000, 0x0A)
        data = b''
        for bank in range(banks):
            write_reg(0x4000, bank)
            data += read_range(0xA000, 0x2000)
        write_reg(0x0000, 0x00)
        return data
    s1 = read_sram()
    s2 = read_sram()
    print('SRAM %d bytes, two reads identical: %s' % (len(s1), s1 == s2))
    open(OUT + r'\gbcamera.sav', 'wb').write(s1)
    print('saved', OUT + r'\gbcamera.sav')

wr(DONE, b'\x00')
wr(CMD, b'\x03')
time.sleep(0.2)
print('restarts %d, retries %d, reconnects %d' % (rd(BOOT, 1)[0], stats['retries'], stats['reconnects']))
print('bus released. Replug the writer to restore vendor firmware.')
