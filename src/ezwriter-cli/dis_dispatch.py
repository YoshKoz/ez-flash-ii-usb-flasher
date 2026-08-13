import struct

with open("tusbez.bin", "rb") as _fh:
    fw = _fh.read()
with open("loader_table2.bin", "rb") as _fh:
    loader = _fh.read()

count = struct.unpack_from("<H", loader, 8)[0]
off = 10
buf = bytearray(fw)
for _ in range(count):
    addr = struct.unpack_from("<H", loader, off)[0]
    ln = loader[off + 2]
    off += 3
    buf[addr : addr + ln] = loader[off : off + ln]
    off += ln


def dis(start, length=256):
    pc = start
    end = start + length
    lines = []
    while pc < end and pc < len(buf):
        op = buf[pc]

        def b1(pc=pc):
            return buf[pc + 1]

        def b2(pc=pc):
            return buf[pc + 2]

        def rel(r, pc=pc):
            return pc + 2 + (r if r < 128 else r - 256)

        def rel3(r, pc=pc):
            return pc + 3 + (r if r < 128 else r - 256)

        def addr16(pc=pc):
            return (buf[pc + 1] << 8) | buf[pc + 2]

        if op == 0x02:
            lines.append(f"{pc:04X}: LJMP      0x{addr16():04X}")
            pc += 3
        elif op == 0x12:
            lines.append(f"{pc:04X}: LCALL     0x{addr16():04X}")
            pc += 3
        elif op == 0x22:
            lines.append(f"{pc:04X}: RET")
            pc += 1
        elif op == 0x80:
            t = rel(b1())
            lines.append(f"{pc:04X}: SJMP      0x{t:04X}")
            pc += 2
        elif op == 0x70:
            t = rel(b1())
            lines.append(f"{pc:04X}: JNZ       0x{t:04X}")
            pc += 2
        elif op == 0x60:
            t = rel(b1())
            lines.append(f"{pc:04X}: JZ        0x{t:04X}")
            pc += 2
        elif op == 0x20:
            t = pc + 3 + (b2() if b2() < 128 else b2() - 256)
            lines.append(f"{pc:04X}: JB        {b1():02X}, 0x{t:04X}")
            pc += 3
        elif op == 0x30:
            t = pc + 3 + (b2() if b2() < 128 else b2() - 256)
            lines.append(f"{pc:04X}: JNB       {b1():02X}, 0x{t:04X}")
            pc += 3
        elif op == 0x10:
            t = pc + 3 + (b2() if b2() < 128 else b2() - 256)
            lines.append(f"{pc:04X}: JBC       {b1():02X}, 0x{t:04X}")
            pc += 3
        elif op == 0xB4:
            t = rel3(b2())
            lines.append(f"{pc:04X}: CJNE      A,#{b1():02X}, 0x{t:04X}")
            pc += 3
        elif op == 0xB5:
            t = rel3(b2())
            lines.append(f"{pc:04X}: CJNE      A,[{b1():02X}], 0x{t:04X}")
            pc += 3
        elif op == 0xD5:
            t = rel3(b2())
            lines.append(f"{pc:04X}: DJNZ      [{b1():02X}], 0x{t:04X}")
            pc += 3
        elif op == 0x73:
            lines.append(f"{pc:04X}: JMP       @A+DPTR  ; *** JUMP TABLE ***")
            pc += 1
        elif op == 0x83:
            lines.append(f"{pc:04X}: MOVC      A,@A+PC")
            pc += 1
        elif op == 0x93:
            lines.append(f"{pc:04X}: MOVC      A,@A+DPTR")
            pc += 1
        elif op == 0x90:
            lines.append(f"{pc:04X}: MOV       DPTR,#0x{addr16():04X}")
            pc += 3
        elif op == 0xE0:
            lines.append(f"{pc:04X}: MOVX      A,@DPTR")
            pc += 1
        elif op == 0xF0:
            lines.append(f"{pc:04X}: MOVX      @DPTR,A")
            pc += 1
        elif op == 0x74:
            lines.append(f"{pc:04X}: MOV       A,#0x{b1():02X}")
            pc += 2
        elif op == 0xE4:
            lines.append(f"{pc:04X}: CLR       A")
            pc += 1
        elif op == 0xF5:
            lines.append(f"{pc:04X}: MOV       [0x{b1():02X}],A")
            pc += 2
        elif op == 0xE5:
            lines.append(f"{pc:04X}: MOV       A,[0x{b1():02X}]")
            pc += 2
        elif op == 0xA3:
            lines.append(f"{pc:04X}: INC       DPTR")
            pc += 1
        elif op == 0x04:
            lines.append(f"{pc:04X}: INC       A")
            pc += 1
        elif op == 0x14:
            lines.append(f"{pc:04X}: DEC       A")
            pc += 1
        elif op == 0x44:
            lines.append(f"{pc:04X}: ORL       A,#0x{b1():02X}")
            pc += 2
        elif op == 0x54:
            lines.append(f"{pc:04X}: ANL       A,#0x{b1():02X}")
            pc += 2
        elif op == 0x64:
            lines.append(f"{pc:04X}: XRL       A,#0x{b1():02X}")
            pc += 2
        elif op == 0x65:
            lines.append(f"{pc:04X}: XRL       A,[0x{b1():02X}]")
            pc += 2
        elif op == 0x75:
            lines.append(f"{pc:04X}: MOV       [0x{b1():02X}],#0x{b2():02X}")
            pc += 3
        elif op == 0xC3:
            lines.append(f"{pc:04X}: CLR       C")
            pc += 1
        elif op == 0x33:
            lines.append(f"{pc:04X}: RLC       A")
            pc += 1
        elif op == 0x03:
            lines.append(f"{pc:04X}: RR        A")
            pc += 1
        elif op == 0x13:
            lines.append(f"{pc:04X}: RRC       A")
            pc += 1
        elif op == 0xEF:
            lines.append(f"{pc:04X}: MOV       A,R7")
            pc += 1
        elif op == 0xEE:
            lines.append(f"{pc:04X}: MOV       A,R6")
            pc += 1
        elif op == 0xED:
            lines.append(f"{pc:04X}: MOV       A,R5")
            pc += 1
        elif op == 0xEC:
            lines.append(f"{pc:04X}: MOV       A,R4")
            pc += 1
        elif op == 0x25:
            lines.append(f"{pc:04X}: ADD       A,[0x{b1():02X}]")
            pc += 2
        elif op == 0x24:
            lines.append(f"{pc:04X}: ADD       A,#0x{b1():02X}")
            pc += 2
        elif op == 0x34:
            lines.append(f"{pc:04X}: ADDC      A,#0x{b1():02X}")
            pc += 2
        elif op == 0xC0:
            lines.append(f"{pc:04X}: PUSH      [0x{b1():02X}]")
            pc += 2
        elif op == 0xD0:
            lines.append(f"{pc:04X}: POP       [0x{b1():02X}]")
            pc += 2
        elif op == 0xF8:
            lines.append(f"{pc:04X}: MOV       R0,A")
            pc += 1
        elif op == 0xF9:
            lines.append(f"{pc:04X}: MOV       R1,A")
            pc += 1
        elif op == 0xFA:
            lines.append(f"{pc:04X}: MOV       R2,A")
            pc += 1
        elif op == 0xFB:
            lines.append(f"{pc:04X}: MOV       R3,A")
            pc += 1
        elif op == 0xFC:
            lines.append(f"{pc:04X}: MOV       R4,A")
            pc += 1
        elif op == 0xFD:
            lines.append(f"{pc:04X}: MOV       R5,A")
            pc += 1
        elif op == 0xFE:
            lines.append(f"{pc:04X}: MOV       R6,A")
            pc += 1
        elif op == 0xFF:
            lines.append(f"{pc:04X}: MOV       R7,A")
            pc += 1
        elif op == 0xE8:
            lines.append(f"{pc:04X}: MOV       A,R0")
            pc += 1
        elif op == 0xE9:
            lines.append(f"{pc:04X}: MOV       A,R1")
            pc += 1
        elif op == 0xEA:
            lines.append(f"{pc:04X}: MOV       A,R2")
            pc += 1
        elif op == 0xEB:
            lines.append(f"{pc:04X}: MOV       A,R3")
            pc += 1
        elif op == 0xD3:
            lines.append(f"{pc:04X}: SETB      C")
            pc += 1
        elif op == 0x94:
            lines.append(f"{pc:04X}: SUBB      A,#0x{b1():02X}")
            pc += 2
        else:
            lines.append(f"{pc:04X}: [{op:02X} {buf[pc + 1]:02X} {buf[pc + 2]:02X}] ???")
            pc += 1
    return "\n".join(lines)


print("=== Main cmd dispatch starting at 0x0720 ===")
print(dis(0x0720, 80))
print()
print("=== Around 0x072D (reads 0x7CC0) ===")
print(dis(0x0700, 128))

# Look for JMP @A+DPTR (opcode 0x73) in entire firmware = jump tables
print("\n=== All JMP @A+DPTR (jump tables) ===")
for pc in range(0, len(buf)):
    if buf[pc] == 0x73:
        print(f"  {pc:04X}: JMP @A+DPTR")
        # Show context (what set DPTR before this)
        ctx = dis(max(0, pc - 30), 35)
        for ln in ctx.split("\n"):
            print("    " + ln)
