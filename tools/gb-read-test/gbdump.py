import sys, os, time, hashlib
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import gbrun

CMD, AH, AL, CH, CL, DONE, BUF = 0x0300, 0x0301, 0x0302, 0x0303, 0x0304, 0x0305, 0x0800
OUT = r'C:\Users\yoshi\gb-dumps\pokemon-yellow'
os.makedirs(OUT, exist_ok=True)

dev = gbrun.run(os.path.join(os.path.dirname(os.path.abspath(__file__)), 'gbdump.ihx'), wait=0.5)


def wait_done():
    t0 = time.time()
    while time.time() - t0 < 5:
        if gbrun.a0_read(dev, DONE, 1)[0] == 0xA5:
            return
        time.sleep(0.005)
    raise SystemExit('timeout waiting for the 8051 program')


def send(cmd, a=0, b=0, c=0, d=0):
    gbrun.a0_write(dev, DONE, b'\x00')
    gbrun.a0_write(dev, AH, bytes([a, b, c, d]))
    gbrun.a0_write(dev, CMD, bytes([cmd]))
    wait_done()


def write_reg(addr, val):
    assert addr < 0x8000, 'refusing to write into the SRAM window'
    send(1, addr >> 8, addr & 0xFF, val, 0)


def read_block(addr, n):
    assert n <= 0x1000
    gbrun.a0_write(dev, BUF, b'\xEE' * 0)  # no-op, keeps API symmetric
    send(2, addr >> 8, addr & 0xFF, n >> 8, n & 0xFF)
    return gbrun.a0_read(dev, BUF, n)


def read_range(addr, length):
    out = b''
    while length:
        n = min(0x1000, length)
        out += read_block(addr, n)
        addr += n
        length -= n
    return out


hdr = read_range(0x0100, 0x50)
assert hdr[4:16] == bytes.fromhex('CEED6666CC0D000B03730083'), 'logo mismatch: %s' % hdr[:16].hex(' ')
title = hdr[0x34:0x44].split(b'\0')[0].decode('ascii', 'replace')
ctype, rom_code, ram_code = hdr[0x47], hdr[0x48], hdr[0x49]
banks = (32 << rom_code) // 16
ram_kb = {0: 0, 2: 8, 3: 32, 4: 128, 5: 64}[ram_code]
print('header ok: %s  type %02X  ROM %d KB (%d banks)  RAM %d KB' % (title, ctype, 32 << rom_code, banks, ram_kb))
assert ctype in (0x19, 0x1A, 0x1B, 0x1C, 0x1D, 0x1E), 'this program only knows MBC5 banking'

t0 = time.time()
rom = bytearray(read_range(0x0000, 0x4000))
write_reg(0x3000, 0x00)
for bank in range(1, banks):
    write_reg(0x2000, bank & 0xFF)
    rom += read_range(0x4000, 0x4000)
    if bank % 16 == 0:
        print('  bank %d/%d  %.0fs' % (bank, banks, time.time() - t0))
write_reg(0x2000, 0x01)
rom = bytes(rom)
gsum = (sum(rom) - rom[0x14E] - rom[0x14F]) & 0xFFFF
stored = (rom[0x14E] << 8) | rom[0x14F]
print('ROM %d bytes  sha256 %s' % (len(rom), hashlib.sha256(rom).hexdigest()[:16]))
print('global checksum: stored %04X computed %04X  %s' % (stored, gsum, 'OK' if stored == gsum else 'MISMATCH'))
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

gbrun.a0_write(dev, DONE, b'\x00')
gbrun.a0_write(dev, CMD, b'\x03')
time.sleep(0.2)
print('bus released. Unplug/replug the writer to restore vendor firmware.')
print('files in', OUT)
