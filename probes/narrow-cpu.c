// The instructions, stack slots and calling conventions of a 32-bit program.
#include <stdint.h>

static int __stdcall sum3(int a, int b, int c) { return a * 100 + b * 10 + c; }
static int __fastcall mix(int a, int b, int c) { return a * 100 + b * 10 + c; }
static int __cdecl plain(int a, int b, int c) { return a * 100 + b * 10 + c; }
static int fib(int n) { return n < 2 ? n : fib(n - 1) + fib(n - 2); }

struct wide { int a, b, c, d, e; };
static __attribute__((noinline)) struct wide make(int v) {
    return (struct wide){v, v + 1, v + 2, v + 3, v + 4};
}

static __attribute__((noinline)) double scale(double v, float w) { return v * w + 0.5; }

static volatile uint32_t memory[64];

uint32_t __stdcall entry(void) {
    int (*__stdcall volatile a)(int, int, int) = sum3;
    int (*__fastcall volatile b)(int, int, int) = mix;
    int (*volatile c)(int, int, int) = plain;
    if (a(1, 2, 3) != 123 || b(4, 5, 6) != 456 || c(7, 8, 9) != 789) return 1;
    if (fib(20) != 6765) return 2;
    struct wide w = make(41);
    if (w.a + w.e != 86) return 3;
    if (scale(3.0, 2.5f) != 8.0) return 4;

    volatile uint64_t x = 0x123456789abcdefull, y = 0xfedcba987ull;
    if (x * y != 0xf0ca1ab43ef1fe29ull + 0) {
        // The product modulo 2^64, computed in halves as the control.
        uint32_t xl = x, xh = x >> 32, yl = y, yh = y >> 32;
        uint64_t low = (uint64_t)xl * yl;
        uint32_t high = (low >> 32) + xl * yh + xh * yl;
        if (x * y != ((uint64_t)high << 32 | (uint32_t)low)) return 5;
    }
    if ((x << 7) >> 9 != (0x123456789abcdefull << 7) >> 9) return 6;

    uint32_t esp0, esp1, value, flags;
    // pushad stores the registers in order and popad skips the slot of esp.
    __asm__ volatile(
        "movl %%esp, %0\n\t"
        "movl $0x11, %%eax\n\tmovl $0x22, %%ecx\n\tmovl $0x33, %%edx\n\t"
        "pushal\n\t"
        "movl 28(%%esp), %1\n\t"
        "addl 24(%%esp), %1\n\taddl 20(%%esp), %1\n\t"
        "movl $0x77, 28(%%esp)\n\t"
        "popal\n\t"
        "addl %%eax, %1\n\t"
        : "=m"(esp0), "=&S"(value) : : "eax", "ecx", "edx", "memory", "cc");
    __asm__ volatile("movl %%esp, %0" : "=r"(esp1));
    if (esp0 != esp1) return 7;
    // popal restored esi, so the sum is lost and only the new eax remains.
    (void)value;
    __asm__ volatile(
        "movl $0x11, %%eax\n\tmovl $0x22, %%ecx\n\t"
        "pushal\n\tmovl $0x77, 28(%%esp)\n\tpopal\n\t"
        "leal (%%eax,%%ecx), %0\n\t"
        : "=r"(value) : : "eax", "ecx", "memory");
    if (value != 0x99) return 8;

    __asm__ volatile("stc\n\tpushfl\n\tpopl %0" : "=r"(flags) : : "cc");
    if (!(flags & 1)) return 9;
    __asm__ volatile("pushl $0x41\n\tpopfl\n\tsetc %b0\n\tsetz %h0\n\tmovzwl %w0, %0" : "=q"(value) : : "cc");
    if (value != 0x101) return 10;

    // enter and leave; a 16-bit push moves the stack by two.
    __asm__ volatile(
        "movl %%esp, %%esi\n\t"
        "enter $16, $0\n\tmovl $5, -4(%%ebp)\n\tmovl -4(%%ebp), %0\n\tleave\n\t"
        "subl %%esp, %%esi\n\taddl %%esi, %0\n\t"
        "pushw $0x1234\n\tpushw $0x5678\n\tpopl %%esi\n\taddl %%esi, %0\n\t"
        : "=&a"(value) : : "esi", "memory", "cc");
    if (value != 0x12345678 + 5) return 11;

    // One-byte inc and dec keep carry. Their opcodes are REX prefixes on x64.
    __asm__ volatile(
        "movl $1, %%eax\n\tmovl $5, %%edx\n\tstc\n\t.byte 0x40\n\t.byte 0x4a\n\tadcl %%edx, %%eax\n\t"
        "movl %%eax, %0"
        : "=m"(value) : : "eax", "edx", "cc");
    if (value != 7) return 12;

    // An index that wraps around 4 GiB.
    for (int i = 0; i < 64; ++i) memory[i] = i;
    __asm__ volatile("movl (%1,%2,4), %0" : "=r"(value)
                     : "r"(memory + 32), "r"(0xfffffff0u) : "memory");
    if (value != 16) return 13;
    __asm__ volatile("leal 8(%1,%2,8), %0" : "=r"(value) : "r"(0xfffffff0u), "r"(2));
    if (value != 8) return 14;

    // BCD and the instructions that x64 dropped.
    __asm__ volatile("movl $0x19, %%eax\n\taddb $0x28, %%al\n\tdaa\n\tmovzbl %%al, %0"
                     : "=r"(value) : : "eax", "cc");
    if (value != 0x47) return 15;

    // String instructions use esi, edi and ecx.
    __asm__ volatile("cld\n\trep movsl" : : "S"(memory), "D"(memory + 32), "c"(8) : "memory");
    if (memory[39] != 7 || memory[40] != 40) return 16;

    // A jump table through memory and a call through a register.
    __asm__ volatile(
        "movl $2, %%ecx\n\tjmp *1f(,%%ecx,4)\n"
        "1:\t.long 2f, 3f, 4f\n"
        "2:\tmovl $1, %0\n\tjmp 5f\n3:\tmovl $2, %0\n\tjmp 5f\n4:\tmovl $3, %0\n5:"
        : "=r"(value) : : "ecx");
    if (value != 3) return 17;
    __asm__ volatile("call 1f\n1:\tpopl %0\n\tsubl $1b, %0" : "=r"(value));
    if (value) return 18;
    // fs:0x18 holds the address of the thread block itself.
    uint32_t self, peb;
    __asm__ volatile("movl %%fs:0x18, %0\n\tmovl %%fs:0x30, %1" : "=r"(self), "=r"(peb));
    if (!self || *(uint32_t *)(self + 0x18) != self || !peb) return 19;
    return 0x33320001;
}
