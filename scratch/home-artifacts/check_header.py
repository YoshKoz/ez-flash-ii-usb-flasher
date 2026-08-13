with open(
    r"C:\Development\ez-flash-ii-usb-flasher\scratch\home-artifacts\test_header.bin",
    "rb",
) as f:
    d = f.read()
print("size=%d bytes" % len(d))
print("entry_point=%s" % d[0:4].hex())
print("title=%r" % d[0xA0:0xAC])
print("game_code=%r" % d[0xAC:0xB0])
print("maker_code=%r" % d[0xB0:0xB2])
print("first16=%s" % d[:16].hex())
