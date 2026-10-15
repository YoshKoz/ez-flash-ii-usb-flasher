import os
import sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import gbrun
dev = gbrun.find()
r = gbrun.a0_read(dev, 0x1A00, 0x50)
print('0x0100 entry :', r[0:4].hex(' '))
logo = bytes.fromhex('CEED6666CC0D000B03730083')
print('logo start ok:', r[4:16] == logo)
print('title        :', r[0x34:0x44].decode('ascii', 'replace').rstrip('\0'))
print('CGB flag 0143: %02X' % r[0x43])
print('SGB flag 0146: %02X' % r[0x46])
ct = {0x00:'ROM only',0x01:'MBC1',0x02:'MBC1+RAM',0x03:'MBC1+RAM+BAT',0x0F:'MBC3+TIMER+BAT',0x10:'MBC3+TIMER+RAM+BAT',0x11:'MBC3',0x12:'MBC3+RAM',0x13:'MBC3+RAM+BAT',0x19:'MBC5',0x1A:'MBC5+RAM',0x1B:'MBC5+RAM+BAT',0x1C:'MBC5+RUMBLE',0x1E:'MBC5+RUMBLE+RAM+BAT',0xFC:'POCKET CAMERA'}
print('cart type 0147: %02X %s' % (r[0x47], ct.get(r[0x47], '?')))
print('ROM size 0148: %02X  -> %d KB' % (r[0x48], 32 << r[0x48]))
print('RAM size 0149: %02X' % r[0x49])
print('licensee 014B: %02X  version 014C: %02X' % (r[0x4B], r[0x4C]))
chk = 0
for b in r[0x34:0x4D]:
    chk = (chk - b - 1) & 0xFF
print('header checksum 014D: %02X computed %02X  %s' % (r[0x4D], chk, 'OK' if chk == r[0x4D] else 'MISMATCH'))
print('raw 0x0130..0x014F:', r[0x30:0x50].hex(' '))
