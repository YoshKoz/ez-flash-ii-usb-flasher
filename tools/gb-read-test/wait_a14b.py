import os
import sys, time, winsound
import usb.core
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import gbrun

for i in range(10):
    try:
        gbrun.run(os.path.join(os.path.dirname(os.path.abspath(__file__)), 'gbboot.ihx'), prefill=[(0x0310, 1, 0)], wait=0.5)
        break
    except (usb.core.USBError, SystemExit):
        time.sleep(1.0)
import gbio
gbio.dev = gbrun.find()

good = 0
t0 = time.time()
events = 0
while time.time() - t0 < 180:
    try:
        a = gbio.read(0x0000, 0x40)
        b = gbio.read(0x4000, 0x40)
        logo = gbio.read(0x0104, 12) == bytes.fromhex('CEED6666CC0D000B03730083')
    except SystemExit:
        continue
    ok = logo and a != b
    good = good + 1 if ok else 0
    if ok:
        events += 1
        winsound.Beep(1200, 100)
    if good >= 5:
        for _ in range(3):
            winsound.Beep(1800, 200)
            time.sleep(0.1)
        print('A14 stable, starting dump (%.0fs)' % (time.time() - t0), flush=True)
        exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), 'gbdumpgen.py')).read())
        break
    time.sleep(0.2)
else:
    print('no stable A14 in 180 s; good moments: %d' % events)
    gbio.wr(gbio.DONE, b'\x00')
    gbio.wr(gbio.CMD, b'\x03')
