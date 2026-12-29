// A call of a 32-bit program that finds out whether the other side kept to the
// convention: what it takes off the stack and which registers it leaves alone.
#include <stdint.h>
#include <windows.h>

// Pushes the arguments, calls, and compares the stack pointer and the four
// registers that belong to the caller.
uint64_t checked(void *target, const uint32_t *arguments, int count, volatile LONG *bad);
__asm__(
    ".globl _checked\n_checked:\n"
    "pushl %ebp\n movl %esp,%ebp\n pushl %ebx\n pushl %esi\n pushl %edi\n"
    "subl $16,%esp\n movl %esp,-16(%ebp)\n"
    "movl 16(%ebp),%ecx\n movl 12(%ebp),%edx\n"
    "1: testl %ecx,%ecx\n jz 2f\n pushl -4(%edx,%ecx,4)\n decl %ecx\n jmp 1b\n"
    "2: movl 8(%ebp),%eax\n movl $0x11223344,%ebx\n movl $0x8899aabb,%esi\n movl $0xf0001230,%edi\n"
    "call *%eax\n"
    "cmpl -16(%ebp),%esp\n jne 3f\n"
    "cmpl $0x11223344,%ebx\n jne 3f\n cmpl $0x8899aabb,%esi\n jne 3f\n cmpl $0xf0001230,%edi\n je 4f\n"
    "3: movl 20(%ebp),%ecx\n lock incl (%ecx)\n"
    "4: leal -12(%ebp),%esp\n popl %edi\n popl %esi\n popl %ebx\n popl %ebp\n ret\n");
