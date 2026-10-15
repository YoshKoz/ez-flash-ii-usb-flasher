import sys, os, time, hashlib
import usb.core
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import gbrun

CMD, AH, DONE, BOOT, BUF = 0x0300, 0x0301, 0x0305, 0x0310, 0x0800
OUT = r'C:\Users\yoshi\gb-dumps\pokemon-yellow'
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
assert hdr[4:16] == bytes.fromhex('CEED6666CC0D000B03730083'), 'logo mismatch: %s' % hdr[:16].hex(' ')
title = hdr[0x34:0x44].split(b'\0')[0].decode('ascii', 'replace')
ctype, rom_code, ram_code = hdr[0x47], hdr[0x48], hdr[0x49]
banks = (32 << rom_code) // 16
ram_kb = {0: 0, 2: 8, 3: 32, 4: 128, 5: 64}[ram_code]
print('header ok: %s  type %02X  ROM %d KB (%d banks)  RAM %d KB' % (title, ctype, 32 << rom_code, banks, ram_kb), flush=True)
assert ctype in (0x19, 0x1A, 0x1B, 0x1C, 0x1D, 0x1E), 'this program only knows MBC5 banking'


def bank_read(bank):
    write_reg(0x2000, bank & 0xFF)
    return read_range(0x4000, 0x4000)


t0 = time.time()
rom = bytearray(read_range(0x0000, 0x4000))
write_reg(0x3000, 0x00)
for bank in range(1, banks):
    rom += bank_read(bank)
    if bank % 16 == 0:
        print('  bank %d/%d  %.0fs  retries %d' % (bank, banks, time.time() - t0, stats['retries']), flush=True)
write_reg(0x2000, 0x01)
rom = bytes(rom)
gsum = (sum(rom) - rom[0x14E] - rom[0x14F]) & 0xFFFF
stored = (rom[0x14E] << 8) | rom[0x14F]
print('ROM %d bytes  sha256 %s' % (len(rom), hashlib.sha256(rom).hexdigest()[:16]))
print('global checksum: stored %04X computed %04X  %s' % (stored, gsum, 'OK' if stored == gsum else 'MISMATCH'), flush=True)
open(OUT + r'\pokemon_yellow.gb', 'wb').write(rom)


def read_sram():
    write_reg(0x0000, 0x0A)
    data = b''
    for bank in range(ram_kb // 8):
        write_reg(0x4000, bank)
        data += read_range(0xA000, 0x2000)
    write_reg(0x0000, 0x00)
    return data


s1 = read_sram()
s2 = read_sram()
print('SRAM %d bytes; two reads identical: %s  sha256 %s' % (len(s1), s1 == s2, hashlib.sha256(s1).hexdigest()[:16]))
open(OUT + r'\pokemon_yellow.sav', 'wb').write(s1)
if len(s1) >= 0x8000:
    chk = 255
    for b in s1[0x2598:0x3523]:
        chk = (chk - b) & 0xFF
    print('Gen-1 save checksum: stored %02X computed %02X  %s' % (s1[0x3523], chk, 'OK' if chk == s1[0x3523] else 'MISMATCH'))

wr(DONE, b'\x00')
wr(CMD, b'\x03')
time.sleep(0.2)
print('program restarts (boot counter): %d, command retries: %d, reconnects: %d' % (rd(BOOT, 1)[0], stats['retries'], stats['reconnects']))
print('bus released. Unplug/replug the writer to restore vendor firmware.')
print('files in', OUT)
