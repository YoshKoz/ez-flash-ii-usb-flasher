import os
import sys, collections, hashlib
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import gbio

bank0 = gbio.read(0x0000, 0x40)
groups = collections.defaultdict(list)
for n in range(128):
    gbio.write_reg(0x2000, n)
    s = gbio.read(0x4000, 0x40)
    groups[hashlib.sha1(s).hexdigest()[:8]].append(n)
print('distinct contents at 0x4000..0x403F over 128 bank writes:', len(groups))
b0 = hashlib.sha1(bank0).hexdigest()[:8]
for k, v in groups.items():
    print(' ', k, 'same as bank0 data:', k == b0, ' banks:', v if len(v) < 40 else '%d banks: %s ...' % (len(v), v[:12]))
