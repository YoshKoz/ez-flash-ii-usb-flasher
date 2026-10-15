import time
import usb.core
import gbrun

CMD, AH, DONE, BUF = 0x0300, 0x0301, 0x0305, 0x0800
dev = gbrun.find()


def _retry(f):
    def w(*a):
        global dev
        for _ in range(10):
            try:
                return f(*a)
            except usb.core.USBError:
                time.sleep(0.4)
                for vid, pid in ((0x0548, 0x1005), (0x0547, 0x2131)):
                    d = usb.core.find(idVendor=vid, idProduct=pid)
                    if d is not None:
                        dev = d
                        break
        raise SystemExit('usb keeps failing')
    return w


@_retry
def rd(a, n):
    return gbrun.a0_read(dev, a, n)


@_retry
def wr(a, d):
    return gbrun.a0_write(dev, a, d)


def send(cmd, a=0, b=0, c=0, d=0):
    for _ in range(8):
        wr(DONE, b'\x00')
        wr(AH, bytes([a, b, c, d]))
        wr(CMD, bytes([cmd]))
        t0 = time.time()
        while time.time() - t0 < 0.6:
            if rd(DONE, 1)[0] == 0xA5:
                return
    raise SystemExit('command %d failed' % cmd)


def read(addr, n):
    out = b''
    while n:
        k = min(n, 0x1000)
        send(2, addr >> 8, addr & 0xFF, k >> 8, k & 0xFF)
        out += rd(BUF, k)
        addr += k
        n -= k
    return out


def write_reg(addr, val):
    assert addr < 0x8000
    send(1, addr >> 8, addr & 0xFF, val, 0)
