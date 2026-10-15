        .module gbdiag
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

        mov     r2,#0x00
next:
        mov     dptr,#0x7F96
        mov     a,r2
        movx    @dptr,a
        mov     dptr,#0x7F97
        mov     a,#0x01
        movx    @dptr,a
        nop
        nop
        mov     dptr,#0x7F98
        mov     a,#0xFD
        movx    @dptr,a
        nop
        nop
        mov     dptr,#0x4000
        movx    a,@dptr
        mov     r3,a
        mov     dptr,#0x7F99
        movx    a,@dptr
        mov     r4,a
        mov     dptr,#0x7F98
        mov     a,#0x7F
        movx    @dptr,a
        mov     dpl,r2
        mov     dph,#0x1A
        mov     a,r3
        movx    @dptr,a
        mov     dph,#0x1B
        mov     a,r4
        movx    @dptr,a
        inc     r2
        cjne    r2,#0x50,next

        clr     a
        mov     dptr,#0x7F9C
        movx    @dptr,a
        mov     dptr,#0x7F9D
        movx    @dptr,a
        mov     dptr,#0x7F9E
        movx    @dptr,a
        mov     dptr,#0x1A90
        mov     a,#0xA5
        movx    @dptr,a
done:
        sjmp    done
