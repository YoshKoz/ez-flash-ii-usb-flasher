import hashlib, collections
d = r'C:\Users\yoshi\gb-dumps\pokemon-yellow'
rom = open(d + r'\pokemon_yellow.gb', 'rb').read()
sav = open(d + r'\pokemon_yellow.sav', 'rb').read()
print('ROM sha1  :', hashlib.sha1(rom).hexdigest())
print('ROM sha256:', hashlib.sha256(rom).hexdigest())
print('ROM crc32 : %08X' % (__import__('zlib').crc32(rom) & 0xFFFFFFFF))

print('SAV size', len(sav))
for b in range(4):
    blk = sav[b * 0x2000:(b + 1) * 0x2000]
    c = collections.Counter(blk)
    print(' bank %d: sha %s  0x00:%4d 0xFF:%4d distinct:%3d  head %s' % (b, hashlib.sha256(blk).hexdigest()[:8], c[0], c[0xFF], len(c), blk[:8].hex(' ')))
print('banks identical to each other:', len({sav[i * 0x2000:(i + 1) * 0x2000] for i in range(4)}) == 1)

charmap = {i: chr(ord('A') + i - 0x80) for i in range(0x80, 0x9A)}
charmap.update({i: chr(ord('a') + i - 0xA0) for i in range(0xA0, 0xBA)})
charmap.update({0x50: '@', 0x7F: ' '})
name = sav[0x2598:0x2598 + 11]
print('player name @0x2598:', name.hex(' '), '->', ''.join(charmap.get(x, '?') for x in name))

def gen1(sav, start, end):
    c = 255
    for x in sav[start:end + 1]:
        c = (c - x) & 0xFF
    return c

print('main checksum 0x2598..0x3522 computed %02X stored %02X' % (gen1(sav, 0x2598, 0x3522), sav[0x3523]))
print('bytes around 0x3520:', sav[0x3518:0x3530].hex(' '))
