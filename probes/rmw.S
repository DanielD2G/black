.intel_syntax noprefix
.text
.globl entry
entry:
 sub rsp,72
#ifdef SPARSE
 xor ecx,ecx
 mov edx,4096
 mov r8d,0x3000
 mov r9d,4
 call [rip+__imp_VirtualAlloc]
 test rax,rax
 jz .Lfailed
 mov r10,rax
#else
 lea r10,[rsp+40]
#endif
 mov r11d,200000
 mov r9d,0x97369
 xor edx,edx
.Lgroup:
 mov qword ptr [r10],0
 mov r8d,15
.Lreduce:
 imul r9d,r9d,1103515245
 add r9d,12345
 cmp r9d,0x240
 setb al
 setg cl
 or byte ptr [r10+3],al
 or byte ptr [r10+1],cl
 test r9d,0x08000000
 setz al
 or byte ptr [r10+4],al
 or byte ptr [r10+2],r9b
 or byte ptr [r10+6],r8b
 dec r8d
 jnz .Lreduce
 add rdx,[r10]
 dec r11d
 jnz .Lgroup
 mov rax,rdx
.Lfailed:
 add rsp,72
 ret
