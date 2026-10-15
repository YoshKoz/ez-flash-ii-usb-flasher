import os
import sys, time, winsound
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import gbio

good = 0
t0 = time.time()
while time.time() - t0 < 150:
    try:
        a = gbio.read(0x0000, 0x40)
        b = gbio.read(0x4000, 0x40)
        logo = gbio.read(0x0104, 12) == bytes.fromhex('CEED6666CC0D000B03730083')
    except SystemExit:
        continue
    ok = logo and a != b
    good = good + 1 if ok else 0
    print('%3.0fs logo=%s A14=%s streak=%d' % (time.time() - t0, logo, a != b, good), flush=True)
    if ok:
        winsound.Beep(1200, 120)
    if good >= 5:
        for _ in range(3):
            winsound.Beep(1800, 200)
            time.sleep(0.1)
        print('A14 stable, starting dump', flush=True)
        exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), 'gbdumpgen.py')).read())
        break
    time.sleep(0.3)
else:
    print('A14 never became stable within 150 s')
    gbio.wr(gbio.DONE, b'\x00')
    gbio.wr(gbio.CMD, b'\x03')
