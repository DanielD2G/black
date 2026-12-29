.intel_syntax noprefix
.text
.globl entry
entry:
 mov r8d,2500000
 mov eax,0x46275
 xor edx,edx
 lea r10,[rip+.table]
.loop:
 imul eax,eax,1566083941
 add eax,121
 mov r9d,eax
 mov ecx,eax
 shr ecx,9
 and ecx,31
 shr r9d,cl
 movzx r11d,r9b
 and r11d,15
 movzx r11d,byte ptr [r10+r11]
 cmp ecx,7
 jb .small
 xor edx,r11d
 and r9d,0x7ff
 jmp .both
.small:
 shl r11d,cl
 add edx,r11d
.both:
 sub r9d,r11d
 imul r9d,eax
 sar r9d,6
 add edx,r9d
 dec r8d
 jne .loop
 mov eax,edx
 ret
.section .rdata,"dr"
.table: .byte 14,64,137,111,153,249,31,10,0,23,28,117,5,70,255,19
