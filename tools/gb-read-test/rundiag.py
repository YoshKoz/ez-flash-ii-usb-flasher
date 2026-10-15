import subprocess, os, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import gbrun

sdcc = r'C:\Program Files\SDCC\bin'
env = dict(os.environ, PATH=sdcc + ';' + os.environ['PATH'])
os.chdir(os.path.dirname(os.path.abspath(__file__)))
for f in ('gbdiag.rel', 'gbdiag.lst', 'gbdiag.sym', 'gbdiag.ihx'):
    if os.path.exists(f):
        os.remove(f)
subprocess.run([sdcc + r'\sdas8051.exe', '-los', 'gbdiag.asm'], env=env, check=True)
subprocess.run([sdcc + r'\sdld.exe', '-n', '-i', 'gbdiag.ihx', 'gbdiag.rel'], env=env, check=True)

dev = gbrun.run('gbdiag.ihx', prefill=[(0x1A00, 0xA0, 0xEE), (0x1B00, 0x50, 0xEE)], marker=0x1A90)
print('marker @0x1A90: %02X' % gbrun.a0_read(dev, 0x1A90, 1)[0])
res = gbrun.a0_read(dev, 0x1A00, 0x50)
pins = gbrun.a0_read(dev, 0x1B00, 0x50)
print('cart bytes (MOVX @0x4000):', res[:16].hex(' '))
print('PINSA snapshot           :', pins[:16].hex(' '))
print('all cart bytes distinct values:', sorted(set(res)))
print('regs after: OUTA..OEC ', gbrun.a0_read(dev, 0x7F96, 9).hex(' '))
