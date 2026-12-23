.text
.globl entry
entry:
    mov $1000000, %eax
1:  pause
    sub $1, %eax
    jnz 1b
    ret
