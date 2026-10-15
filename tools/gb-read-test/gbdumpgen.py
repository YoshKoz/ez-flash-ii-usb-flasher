import sys, os, re, time, hashlib, zlib, collections
import usb.core
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import gbrun

CMD, AH, DONE, BOOT, BUF = 0x0300, 0x0301, 0x0305, 0x0310, 0x0800
dev = gbrun.run(os.path.join(os.path.dirname(os.path.abspath(__file__)), 'gbboot.ihx'), prefill=[(BOOT, 1, 0)], wait=0.5)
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
assert hdr[4:16] == bytes.fromhex('CEED6666CC0D000B03730083'), 'logo mismatch: %s' % hdr[:16].hex(' ')
title = hdr[0x34:0x44].split(b'\0')[0].decode('ascii', 'replace')
ctype, rom_code, ram_code = hdr[0x47], hdr[0x48], hdr[0x49]
banks = max(2, (32 << rom_code) // 16)
ram_kb = {0: 0, 1: 2, 2: 8, 3: 32, 4: 128, 5: 64}[ram_code]
safe = re.sub(r'[^A-Za-z0-9_-]', '_', title) or 'cart'
OUT = r'C:\Users\yoshi\gb-dumps\%s' % safe
os.makedirs(OUT, exist_ok=True)
print('header ok: %s  type %02X  ROM %d KB (%d banks)  RAM %d KB' % (title, ctype, 32 << rom_code, banks, ram_kb), flush=True)

if ctype in (0x00, 0x08, 0x09):
    kind = 'none'
elif ctype in (0x01, 0x02, 0x03):
    kind = 'mbc1'
elif ctype in (0x05, 0x06):
    kind = 'mbc2'
elif ctype in (0x0F, 0x10, 0x11, 0x12, 0x13):
    kind = 'mbc3'
elif ctype in (0x19, 0x1A, 0x1B, 0x1C, 0x1D, 0x1E):
    kind = 'mbc5'
else:
    raise SystemExit('cart type %02X not supported by this script' % ctype)
print('banking:', kind, flush=True)


def select_rom_bank(bank):
    if kind == 'mbc1':
        write_reg(0x4000, (bank >> 5) & 0x03)
        write_reg(0x2000, (bank & 0x1F) or 1)
    elif kind == 'mbc2':
        write_reg(0x2100, bank & 0x0F)
    elif kind == 'mbc3':
        write_reg(0x2000, bank & 0x7F)
    elif kind == 'mbc5':
        write_reg(0x2000, bank & 0xFF)
        write_reg(0x3000, (bank >> 8) & 1)


t0 = time.time()
rom = bytearray(read_range(0x0000, 0x4000))
if kind == 'none':
    rom += read_range(0x4000, 0x4000)
else:
    for bank in range(1, banks):
        select_rom_bank(bank)
        rom += read_range(0x4000, 0x4000)
        if bank % 16 == 0:
            print('  bank %d/%d  %.0fs  retries %d' % (bank, banks, time.time() - t0, stats['retries']), flush=True)
rom = bytes(rom)
gsum = (sum(rom) - rom[0x14E] - rom[0x14F]) & 0xFFFF
stored = (rom[0x14E] << 8) | rom[0x14F]
print('ROM %d bytes  sha1 %s' % (len(rom), hashlib.sha1(rom).hexdigest()))
print('crc32 %08X' % (zlib.crc32(rom) & 0xFFFFFFFF))
print('global checksum: stored %04X computed %04X  %s' % (stored, gsum, 'OK' if stored == gsum else 'MISMATCH'), flush=True)
ext = '.gbc' if hdr[0x43] & 0x80 else '.gb'
open(OUT + '\\' + safe + ext, 'wb').write(rom)

if ram_kb and kind in ('mbc3', 'mbc5', 'mbc1'):
    def read_sram():
        write_reg(0x0000, 0x0A)
        data = b''
        for bank in range(ram_kb // 8):
            write_reg(0x4000, bank)
            data += read_range(0xA000, 0x2000)
        write_reg(0x0000, 0x00)
        return data
    s1 = read_sram()
    echo = all(len(set(s1[i * 0x2000:(i + 1) * 0x2000])) == 1 and s1[i * 0x2000] == i for i in range(ram_kb // 8))
    print('SRAM read: %d bytes, looks like bank-number echo (blocked): %s' % (len(s1), echo))
    if not echo:
        s2 = read_sram()
        print('two SRAM reads identical: %s' % (s1 == s2))
        open(OUT + '\\' + safe + '.sav', 'wb').write(s1)
        print('saved', OUT + '\\' + safe + '.sav')

wr(DONE, b'\x00')
wr(CMD, b'\x03')
time.sleep(0.2)
print('restarts %d, retries %d, reconnects %d' % (rd(BOOT, 1)[0], stats['retries'], stats['reconnects']))
print('files in', OUT)
print('Replug the writer USB cable to restore the vendor firmware.')
