import os, subprocess, sys, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import gbrun

sdcc = r'C:\Program Files\SDCC\bin'
env = dict(os.environ, PATH=sdcc + ';' + os.environ['PATH'])
os.chdir(os.path.dirname(os.path.abspath(__file__)))
for f in ('gbvar.rel', 'gbvar.lst', 'gbvar.sym', 'gbvar.ihx'):
    if os.path.exists(f):
        os.remove(f)
subprocess.run([sdcc + r'\sdas8051.exe', '-los', 'gbvar.asm'], env=env, check=True)
subprocess.run([sdcc + r'\sdld.exe', '-n', '-i', 'gbvar.ihx', 'gbvar.rel'], env=env, check=True)

dev = gbrun.run('gbvar.ihx', prefill=[(0x1A00, 0x100, 0xEE)], marker=0x1AF0, wait=1.5)
print('device %04X:%04X, marker %02X' % (dev.idVendor, dev.idProduct, gbrun.a0_read(dev, 0x1AF0, 1)[0]))
names = ['V0 baseline RD low', 'V1 reset pulse + RD low', 'V2 RD+CS low', 'V3 slow RD low', 'V4 reset+RD+CS low slow', 'V5 long settle RD low']
logo = bytes.fromhex('CEED6666CC0D000B03730083')
for i, n in enumerate(names):
    d = gbrun.a0_read(dev, 0x1A00 + 0x20 * i, 0x20)
    print('%-26s %s  logo:%s  distinct:%d' % (n, d[:16].hex(' '), d[4:16] == logo, len(set(d))))
