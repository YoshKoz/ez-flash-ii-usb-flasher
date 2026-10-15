        .module gbdump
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
        clr     a
        mov     dptr,#0x0300
        movx    @dptr,a
        mov     dptr,#0x0305
        movx    @dptr,a
main:
        mov     dptr,#0x0300
        movx    a,@dptr
        jz      main
        cjne    a,#0x01,not_write
        ljmp    do_write
not_write:
        cjne    a,#0x02,not_read
        ljmp    do_read
not_read:
        cjne    a,#0x03,unknown
        ljmp    do_release
unknown:
        ljmp    finish

do_write:
        mov     dptr,#0x0301
        movx    a,@dptr
        mov     r5,a
        inc     dptr
        movx    a,@dptr
        mov     r4,a
        inc     dptr
        movx    a,@dptr
        mov     r3,a
        mov     dptr,#0x0306
        mov     a,#1
        movx    @dptr,a

        mov     a,r5
        jnb     acc.7,dw_ok
        ljmp    finish
dw_ok:
        mov     dptr,#0x7F97
        mov     a,r5
        movx    @dptr,a
        mov     dptr,#0x0306
        mov     a,#2
        movx    @dptr,a

        mov     dptr,#0x7F96
        mov     a,r3
        movx    @dptr,a
        mov     dptr,#0x0306
        mov     a,#3
        movx    @dptr,a

        mov     dptr,#0x7F98
        mov     a,#0xDF
        movx    @dptr,a
        mov     dptr,#0x0306
        mov     a,#4
        movx    @dptr,a

        mov     dptr,#0x7F96
        mov     a,r4
        movx    @dptr,a
        mov     dptr,#0x0306
        mov     a,#5
        movx    @dptr,a

        mov     dptr,#0x7F98
        mov     a,#0xDE
        movx    @dptr,a
        mov     dptr,#0x0306
        mov     a,#6
        movx    @dptr,a

        mov     dptr,#0x7F98
        mov     a,#0xDF
        movx    @dptr,a
        mov     dptr,#0x0306
        mov     a,#7
        movx    @dptr,a

        mov     dptr,#0x7F98
        mov     a,#0x7F
        movx    @dptr,a
        mov     dptr,#0x0306
        mov     a,#8
        movx    @dptr,a

        ljmp    finish

do_read:
        mov     dptr,#0x0301
        movx    a,@dptr
        mov     r5,a
        inc     dptr
        movx    a,@dptr
        mov     r4,a
        inc     dptr
        movx    a,@dptr
        mov     r7,a
        inc     dptr
        movx    a,@dptr
        mov     r6,a
        mov     0x30,#0x08
        mov     0x31,#0x00
rd_next:
        mov     dptr,#0x7F96
        mov     a,r4
        movx    @dptr,a
        mov     dptr,#0x7F97
        mov     a,r5
        movx    @dptr,a
        mov     r0,#0xFD
        mov     a,r5
        jnb     acc.7,rd_rom
        mov     r0,#0xF9
rd_rom:
        mov     dptr,#0x7F98
        mov     a,r0
        movx    @dptr,a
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
        mov     a,0x31
        jnz     rd_b
        inc     0x30
rd_b:
        inc     r4
        cjne    r4,#0x00,rd_a
        inc     r5
rd_a:
        mov     a,r6
        jnz     rd_c
        dec     r7
rd_c:
        dec     r6
        mov     a,r6
        orl     a,r7
        jnz     rd_next
finish:
        mov     dptr,#0x0300
        clr     a
        movx    @dptr,a
        mov     dptr,#0x0305
        mov     a,#0xA5
        movx    @dptr,a
        ljmp    main

do_release:
        clr     a
        mov     dptr,#0x7F9C
        movx    @dptr,a
        mov     dptr,#0x7F9D
        movx    @dptr,a
        mov     dptr,#0x7F9E
        movx    @dptr,a
        ljmp    finish
