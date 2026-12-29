// Functions that Black has not and that a 32-bit program imports, most of them
// by number, as the libraries of Microsoft do. The call answers zero, as it
// does in a 64-bit program, and takes exactly its own arguments off the stack.
#define WIN32_LEAN_AND_MEAN
#include <stdint.h>
#include <windows.h>

// An import without a library for the linker.
#define IMPORT(name, library, entry, more) \
    extern void *const name; \
    __asm__(".section .idata$2,\"w\"\n .rva " #name "_list\n .long 0,0\n .rva " #name "_library,_" #name "\n" \
            ".section .idata$4,\"w\"\n" #name "_list: " entry "\n .long 0\n" \
            ".section .idata$5,\"w\"\n .globl _" #name "\n_" #name ": " entry "\n .long 0\n" \
            ".section .idata$7,\"w\"\n" #name "_library: .asciz \"" library "\"\n .balign 4\n" more "\n.text\n")
#define BY_NUMBER(name, library, number) IMPORT(name, library, ".long 0x80000000+" #number, "")
#define BY_NAME(name, library) \
    IMPORT(name, library, ".rva " #name "_hint", \
           ".section .idata$6,\"w\"\n" #name "_hint: .short 0\n .asciz \"" #name "\"\n .balign 2\n")

BY_NAME(X3DAudioInitialize, "X3DAudio1_7.dll");
BY_NAME(X3DAudioCalculate, "X3DAudio1_7.dll");
BY_NAME(CreateFX, "XAPOFX1_5.dll");
BY_NUMBER(CreateAudioReverb, "XAudio2_8.dll", 2);
BY_NUMBER(CreateAudioVolumeMeter, "XAudio2_9.dll", 3);
BY_NUMBER(CreateFX4, "XAudio2_9.dll", 4);
BY_NUMBER(X3DAudioCalculate5, "XAudio2_8.dll", 5);
BY_NUMBER(X3DAudioInitialize6, "XAudio2_9.dll", 6);
BY_NUMBER(XInputGetKeystroke, "XINPUT1_3.dll", 8);
BY_NUMBER(VariantCopy, "OLEAUT32.dll", 10);
BY_NUMBER(VariantTimeToDosDateTime, "OLEAUT32.dll", 13);
BY_NUMBER(SysAllocStringByteLen, "OLEAUT32.dll", 150);
BY_NUMBER(CreateErrorInfo, "OLEAUT32.dll", 202);
BY_NUMBER(OleLoadPicture, "OLEAUT32.dll", 418);
BY_NUMBER(SetWindowSubclass, "COMCTL32.dll", 410);
BY_NUMBER(DefSubclassProc, "COMCTL32.dll", 413);
BY_NUMBER(ILClone, "SHELL32.dll", 18);
BY_NUMBER(SHCreateMemStream, "SHLWAPI.dll", 12);
BY_NUMBER(WSAAsyncGetServByName, "WS2_32.dll", 107);
// Its first numbers are not those of WS2_32.dll.
BY_NUMBER(inet_addr, "WSOCK32.dll", 10);
BY_NUMBER(inet_ntoa, "WSOCK32.dll", 11);
BY_NUMBER(ioctlsocket, "WSOCK32.dll", 12);
BY_NUMBER(AcceptEx, "WSOCK32.dll", 1141);

// Pushes the arguments and calls. Returns how much the other side took off.
uint32_t taken(void *target, const uint32_t *arguments, uint32_t count, uint32_t *result);
__asm__(
    ".globl _taken\n_taken:\n"
    "pushl %ebp\n movl %esp,%ebp\n pushl %ebx\n pushl %esi\n pushl %edi\n"
    "movl 16(%ebp),%ecx\n movl 12(%ebp),%edx\n"
    "1: testl %ecx,%ecx\n jz 2f\n pushl -4(%edx,%ecx,4)\n decl %ecx\n jmp 1b\n"
    "2: movl %esp,%ebx\n call *8(%ebp)\n"
    "movl 20(%ebp),%ecx\n movl %eax,(%ecx)\n movl %esp,%eax\n subl %ebx,%eax\n"
    "leal -12(%ebp),%esp\n popl %edi\n popl %esi\n popl %ebx\n popl %ebp\n ret\n");

#define LEFT(name, count) {&name, count, 0}
#define TAKEN(name, count) {&name, count, 4 * (count)}
static const struct { void *const *target; uint32_t count, bytes; } calls[] = {
    LEFT(X3DAudioInitialize, 3), LEFT(X3DAudioCalculate, 5), LEFT(CreateFX, 2),
    TAKEN(CreateAudioReverb, 1), TAKEN(CreateAudioVolumeMeter, 1),
    LEFT(CreateFX4, 4), LEFT(X3DAudioCalculate5, 5), LEFT(X3DAudioInitialize6, 3),
    TAKEN(XInputGetKeystroke, 3),
    TAKEN(VariantCopy, 2), TAKEN(VariantTimeToDosDateTime, 4), TAKEN(SysAllocStringByteLen, 2),
    TAKEN(CreateErrorInfo, 1), TAKEN(OleLoadPicture, 5),
    TAKEN(SetWindowSubclass, 4), TAKEN(DefSubclassProc, 4), TAKEN(ILClone, 1), TAKEN(SHCreateMemStream, 2),
    TAKEN(WSAAsyncGetServByName, 6),
    TAKEN(inet_addr, 1), TAKEN(inet_ntoa, 1), TAKEN(ioctlsocket, 3), TAKEN(AcceptEx, 8),
};

uint32_t __stdcall entry(void) {
    static const uint32_t arguments[8];
    for (uint32_t i = 0; i < sizeof calls / sizeof *calls; ++i) {
        // Every import twice: the second call goes another way.
        for (int again = 0; again < 2; ++again) {
            uint32_t result = 1;
            SetLastError(0);
            if (taken(*calls[i].target, arguments, calls[i].count, &result) != calls[i].bytes) return 0x100 + i;
            if (result || GetLastError() != ERROR_PROC_NOT_FOUND) return 0x200 + i;
        }
    }
    return 0x33320016;
}
