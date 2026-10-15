        .module gbvar
        .area   CSEG (CODE)
        ljmp    start
start:
        mov     dptr,#0x7F98
        mov     a,#0x7F
        movx    @dptr,a
        mov     dptr,#0x7F96
        clr     a
        movx    @dptr,a
        mov     dptr,#0x7F97
        movx    @dptr,a
        mov     a,#0xFF
        mov     dptr,#0x7F9E
        movx    @dptr,a
        mov     dptr,#0x7F9D
        movx    @dptr,a
        mov     dptr,#0x7F9C
        movx    @dptr,a

        mov     r1,#0xFF
        lcall   delay
        lcall   delay
        lcall   delay
        lcall   delay

        mov     0x30,#0x1A
        mov     0x31,#0x00
        mov     r0,#0xFD
        mov     r1,#0x00
        lcall   rd32

        lcall   rst
        mov     0x30,#0x1A
        mov     0x31,#0x20
        mov     r0,#0xFD
        mov     r1,#0x00
        lcall   rd32

        mov     0x30,#0x1A
        mov     0x31,#0x40
        mov     r0,#0xF9
        mov     r1,#0x00
        lcall   rd32

        mov     0x30,#0x1A
        mov     0x31,#0x60
        mov     r0,#0xFD
        mov     r1,#0x14
        lcall   rd32

        lcall   rst
        mov     0x30,#0x1A
        mov     0x31,#0x80
        mov     r0,#0xF9
        mov     r1,#0x14
        lcall   rd32

        mov     r1,#0xFF
        lcall   delay
        lcall   delay
        lcall   delay
        lcall   delay
        lcall   delay
        lcall   delay
        lcall   delay
        lcall   delay
        mov     0x30,#0x1A
        mov     0x31,#0xA0
        mov     r0,#0xFD
        mov     r1,#0x00
        lcall   rd32

        clr     a
        mov     dptr,#0x7F9C
        movx    @dptr,a
        mov     dptr,#0x7F9D
        movx    @dptr,a
        mov     dptr,#0x7F9E
        movx    @dptr,a
        mov     dptr,#0x1AF0
        mov     a,#0xA5
        movx    @dptr,a
done:
        sjmp    done

rd32:
        mov     r2,#0x00
r_next:
        mov     dptr,#0x7F96
        mov     a,r2
        movx    @dptr,a
        mov     dptr,#0x7F97
        mov     a,#0x01
        movx    @dptr,a
        lcall   delay
        mov     dptr,#0x7F98
        mov     a,r0
        movx    @dptr,a
        lcall   delay
        nop
        nop
        mov     dptr,#0x4000
        movx    a,@dptr
        mov     r3,a
        mov     dptr,#0x7F98
        mov     a,#0x7F
        movx    @dptr,a
        mov     dph,0x30
        mov     dpl,0x31
        mov     a,r3
        movx    @dptr,a
        inc     0x31
        inc     r2
        cjne    r2,#0x20,r_next
        ret

rst:
        mov     dptr,#0x7F98
        mov     a,#0x77
        movx    @dptr,a
        mov     r1,#0xFF
        lcall   delay
        mov     a,#0x7F
        movx    @dptr,a
        mov     r1,#0xFF
        lcall   delay
        lcall   delay
        ret

delay:
        mov     a,r1
        jz      d_end
        mov     r6,a
d_l:
        mov     r7,#0x10
d_m:
        djnz    r7,d_m
        djnz    r6,d_l
d_end:
        ret
