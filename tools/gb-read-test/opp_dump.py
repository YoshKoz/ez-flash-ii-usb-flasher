import sys, os, time, pickle, hashlib, zlib, winsound
import usb.core
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import gbrun

PROG = os.path.join(os.path.dirname(os.path.abspath(__file__)), 'opp_progress.pkl')
OUT = r'C:\Users\yoshi\gb-dumps\PM_CRYSTAL'
os.makedirs(OUT, exist_ok=True)
LOGO = bytes.fromhex('CEED6666CC0D000B03730083')
BANKS = 128
BUDGET = 540

for i in range(10):
    try:
        gbrun.run(os.path.join(os.path.dirname(os.path.abspath(__file__)), 'gbboot.ihx'), prefill=[(0x0310, 1, 0)], wait=0.5)
        break
    except (usb.core.USBError, SystemExit):
        time.sleep(1.0)
import gbio
gbio.dev = gbrun.find()

state = pickle.load(open(PROG, 'rb')) if os.path.exists(PROG) else {'bank0': None, 'banks': {}}


def save():
    pickle.dump(state, open(PROG, 'wb'))


def good_lines():
    return gbio.read(0x0104, 12) == LOGO


t0 = time.time()
attempts = 0
while time.time() - t0 < BUDGET:
    todo = [n for n in range(1, BANKS) if n not in state['banks']]
    if state['bank0'] is not None and not todo:
        break
    try:
        if not good_lines():
            continue
        if state['bank0'] is None:
            a = gbio.read(0x0000, 0x4000)
            b = gbio.read(0x0000, 0x4000)
            if a == b and good_lines():
                state['bank0'] = a
                save()
                winsound.Beep(500, 120)
                print('bank 0 captured (%.0fs)' % (time.time() - t0), flush=True)
            continue
        n = todo[0]
        attempts += 1
        gbio.write_reg(0x2000, n)
        if gbio.read(0x4000, 0x40) == state['bank0'][:0x40]:
            continue
        data = gbio.read(0x4000, 0x4000)
        if not good_lines() or data[:0x40] == state['bank0'][:0x40] or gbio.read(0x4000, 0x40) != data[:0x40]:
            continue
        state['banks'][n] = data
        save()
        winsound.Beep(900, 100)
        print('bank %d captured (%d/%d) %.0fs attempts %d' % (n, len(state['banks']) + 1, BANKS, time.time() - t0, attempts), flush=True)
    except (SystemExit, usb.core.USBError):
        time.sleep(0.2)

todo = [n for n in range(1, BANKS) if n not in state['banks']]
print('done: %d/%d banks, missing %d' % (len(state['banks']) + (1 if state['bank0'] else 0), BANKS, len(todo)), flush=True)
if state['bank0'] is not None and not todo:
    rom = state['bank0'] + b''.join(state['banks'][n] for n in range(1, BANKS))
    gsum = (sum(rom) - rom[0x14E] - rom[0x14F]) & 0xFFFF
    stored = (rom[0x14E] << 8) | rom[0x14F]
    hashes = [hashlib.sha1(rom[i * 0x4000:(i + 1) * 0x4000]).hexdigest() for i in range(BANKS)]
    print('ROM %d bytes sha1 %s crc32 %08X' % (len(rom), hashlib.sha1(rom).hexdigest(), zlib.crc32(rom) & 0xFFFFFFFF))
    print('global checksum: stored %04X computed %04X %s' % (stored, gsum, 'OK' if stored == gsum else 'MISMATCH'))
    print('duplicate banks:', len(hashes) - len(set(hashes)))
    open(OUT + r'\PM_CRYSTAL.opp.gbc', 'wb').write(rom)
    for _ in range(3):
        winsound.Beep(1800, 200)
        time.sleep(0.1)
else:
    print('missing banks:', todo[:40], '...' if len(todo) > 40 else '')
    print('progress saved; run again to resume')
gbio.wr(gbio.DONE, b'\x00')
gbio.wr(gbio.CMD, b'\x03')
