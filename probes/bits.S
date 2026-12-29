.intel_syntax noprefix
.text
.globl entry
entry:
 mov r8d, 2000000
 mov eax, 0x69abcdef
 mov edx, 0x37ac745f
 lea rcx, [rdx+3]
.again:
 imul edx,edx,1103515245
 add edx,12345
 mov ecx,edx
 mov r9d,edx
 shr r9d,cl
 xor eax,r9d
 mov ecx,eax
 and ecx,15
 cmp ecx,9
 jae .upper
 mov r10d,eax
 shl r10d,cl
 xor edx,r10d
 add edx,9
 jmp .next
.upper:
 mov r10d,edx
 shr r10d,cl
 sub eax,r10d
 or edx,eax
.next:
 dec r8d
 test r8d,r8d
 jne .again
 xor eax,edx
 ret
