// What a 32-bit program gets back from its windows: the procedures that it
// reads and replaces, and the structures whose size it passes as a number.
#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0a00
#include <windows.h>
#include <psapi.h>
#include <stdint.h>

#define CHECK(test) do { if (!(test)) return __LINE__; } while (0)
#define HEADER sizeof(RAWINPUTHEADER)
#define FAIL ((UINT)-1)
#define TASK (WM_APP + 2)

_Static_assert(sizeof(WNDCLASSEXW) == 48 && sizeof(MSG) == 28 && HEADER == 16 && sizeof(RAWINPUT) == 40, "Win32");
_Static_assert(sizeof(BITMAP) == 24 && sizeof(DIBSECTION) == 84 && sizeof(LOGBRUSH) == 12, "Win32");

// The notices of the program itself have more behind the header of all.
typedef struct { NMHDR header; int row; POINT at; const char *text; } Notice;

static HWND window;
static WNDPROC previous;
static int first, second, third, ticks, hooked;
static LPARAM input;
static const Notice *sent;

void *memset(void *to, int value, size_t size) {
    void *at = to;
    __asm__ volatile("rep stosb" : "+D"(at), "+c"(size) : "a"(value) : "memory");
    return to;
}

static LRESULT CALLBACK original(HWND h, UINT message, WPARAM w, LPARAM l) {
    if (message == TASK) {
        ++first;
        return w + l;
    }
    if (message == WM_NCCREATE && ((CREATESTRUCTA *)l)->lpCreateParams != (void *)0x55) return FALSE;
    if (message == WM_INPUT) {
        input = l;
        return 0;
    }
    if (message == WM_NOTIFY) {
        Notice *notice = (Notice *)l;
        notice->at.y += 5;
        return notice == sent && notice->row == 7 && notice->text[1] == 'o' ? w : 0;
    }
    return DefWindowProcA(h, message, w, l);
}

static LRESULT CALLBACK subclass(HWND h, UINT message, WPARAM w, LPARAM l) {
    if (message == TASK) ++second;
    if (message == WM_COPYDATA) {
        COPYDATASTRUCT *data = (COPYDATASTRUCT *)l;
        return data->dwData == 7 && data->cbData == 3 && ((char *)data->lpData)[2] == 'c' ? 77 : 0;
    }
    return CallWindowProcA(previous, h, message, w, l);
}

static LRESULT CALLBACK replaced(HWND h, UINT message, WPARAM w, LPARAM l) {
    if (message == WM_CREATE) {
        const CREATESTRUCTA *create = (const CREATESTRUCTA *)l;
        third = create->lpCreateParams == (void *)0x66 && create->cx == 30 && create->cy == 40 &&
                !lstrcmpA(create->lpszName, "third");
    }
    return DefWindowProcA(h, message, w, l);
}

static VOID CALLBACK tick(HWND h, UINT message, UINT_PTR id, DWORD time) {
    (void)time;
    if (h == window && message == WM_TIMER && id == 12 && KillTimer(h, id)) ++ticks;
}

// It can change the message on its way.
static LRESULT CALLBACK hook(int code, WPARAM w, LPARAM l) {
    MSG *message = (MSG *)l;
    if (code == HC_ACTION && w == PM_REMOVE && message->message == TASK && message->lParam == 5) {
        ++hooked;
        message->lParam = 6;
        message->pt.y = 1234;
    }
    return CallNextHookEx(0, code, w, l);
}

static int procedures(HINSTANCE module) {
    WNDCLASSA class = {.lpfnWndProc = original, .hInstance = module, .lpszClassName = "Narrow", .cbWndExtra = 8,
                       .cbClsExtra = 4};
    CHECK(RegisterClassA(&class));
    window = CreateWindowExA(0, "Narrow", "first", WS_POPUP | WS_VISIBLE, 100, 80, 120, 100, 0, 0, module,
                             (void *)0x55);
    CHECK(window);
    // Libraries compare it with their own and call it.
    CHECK((WNDPROC)GetWindowLongA(window, GWL_WNDPROC) == original);
    CHECK((WNDPROC)GetWindowLongW(window, GWL_WNDPROC) == original);
    CHECK((WNDPROC)GetClassLongA(window, GCL_WNDPROC) == original);
    CHECK((WNDPROC)GetClassLongW(window, GCL_WNDPROC) == original);
    CHECK(((WNDPROC)GetWindowLongA(window, GWL_WNDPROC))(window, TASK, 2, 3) == 5 && first == 1);
    WNDCLASSEXW info = {.cbSize = sizeof info};
    CHECK(GetClassInfoExW(module, L"Narrow", &info) && info.cbSize == sizeof info);
    CHECK(info.lpfnWndProc == original && info.hInstance == module && info.cbWndExtra == 8);

    previous = (WNDPROC)SetWindowLongA(window, GWL_WNDPROC, (LONG)subclass);
    CHECK(previous == original && (WNDPROC)GetWindowLongA(window, GWL_WNDPROC) == subclass);
    CHECK((WNDPROC)GetClassLongA(window, GCL_WNDPROC) == original);
    for (int i = 1; i <= 3; ++i)
        CHECK(SendMessageA(window, TASK, i, 40) == i + 40 && first == i + 1 && second == i);
    COPYDATASTRUCT data = {7, 3, "abc"};
    DWORD_PTR result = 0;
    CHECK(SendMessageA(window, WM_COPYDATA, 0, (LPARAM)&data) == 77);
    CHECK(SendMessageTimeoutA(window, WM_COPYDATA, 0, (LPARAM)&data, SMTO_NORMAL, 100, &result) && result == 77);
    Notice notice = {{window, 3, (UINT)-101}, 7, {1, 2}, "row"};
    sent = &notice;
    CHECK(SendMessageA(window, WM_NOTIFY, 3, (LPARAM)&notice) == 3 && notice.at.y == 7);
    CHECK(SendMessageTimeoutA(window, WM_NOTIFY, 4, (LPARAM)&notice, SMTO_NORMAL, 100, &result) && result == 4);
    CHECK(CallWindowProcA(original, window, WM_NOTIFY, 5, (LPARAM)&notice) == 5 && notice.at.y == 17);
    CHECK((WNDPROC)SetWindowLongW(window, GWL_WNDPROC, (LONG)previous) == subclass);
    CHECK((WNDPROC)GetWindowLongW(window, GWL_WNDPROC) == original);
    CHECK(SendMessageW(window, TASK, 1, 1) == 2 && second == 3);

    // Numbers of the program are not addresses, whatever they look like.
    static const DWORD numbers[] = {1, 0x7fffffff, 0xefffffff, 0xf0000010, 0xf0100000, 0xf0100010, 0xf0100020,
                                    0xf0200010, 0xfffe0000, 0xffff0000, 0xffffffff};
    for (unsigned i = 0; i < sizeof numbers / sizeof *numbers; ++i) {
        SetWindowLongA(window, GWL_USERDATA, (LONG)numbers[i]);
        SetWindowLongA(window, 4, (LONG)numbers[i]);
        SetClassLongA(window, 0, (LONG)numbers[i]);
        CHECK((DWORD)GetWindowLongA(window, GWL_USERDATA) == numbers[i]);
        CHECK((DWORD)GetWindowLongW(window, 4) == numbers[i] && !GetWindowLongW(window, 0));
        CHECK(GetClassLongA(window, 0) == numbers[i]);
    }
    CHECK(GetWindowLongA(window, GWL_STYLE) < 0 && (HINSTANCE)GetWindowLongA(window, GWL_HINSTANCE) == module);

    // The next windows of the class get the new one, with its types.
    CHECK((WNDPROC)SetClassLongA(window, GCL_WNDPROC, (LONG)replaced) == original);
    HWND other = CreateWindowExA(0, "Narrow", "third", WS_POPUP, 1, 2, 30, 40, 0, 0, module, (void *)0x66);
    CHECK(other && third && (WNDPROC)GetWindowLongA(other, GWL_WNDPROC) == replaced);
    CHECK((WNDPROC)GetClassLongA(other, GCL_WNDPROC) == replaced);
    // The old one can lie anywhere until it is called.
    CHECK(SetPropA(other, "old", (HANDLE)SetWindowLongA(other, GWL_WNDPROC, (LONG)original)));
    CHECK((WNDPROC)GetPropA(other, "old") == replaced && DestroyWindow(other));

    // A function of Windows is an address of the program too.
    class.lpfnWndProc = DefWindowProcA;
    class.lpszClassName = "Default";
    CHECK(RegisterClassA(&class));
    other = CreateWindowExA(0, "Default", "", WS_POPUP, 1, 2, 30, 40, 0, 0, module, 0);
    CHECK(other && (WNDPROC)GetWindowLongA(other, GWL_WNDPROC) == DefWindowProcA);
    CHECK((WNDPROC)GetClassLongA(other, GCL_WNDPROC) == DefWindowProcA);
    previous = (WNDPROC)SetWindowLongA(other, GWL_WNDPROC, (LONG)subclass);
    CHECK(previous == DefWindowProcA && SendMessageA(other, WM_SETTEXT, 0, (LPARAM) "text"));
    char text[8];
    CHECK(GetWindowTextA(other, text, sizeof text) == 4 && text[3] == 't');
    CHECK((WNDPROC)SetWindowLongA(other, GWL_WNDPROC, (LONG)DefWindowProcA) == subclass);
    CHECK((WNDPROC)GetWindowLongA(other, GWL_WNDPROC) == DefWindowProcA && DestroyWindow(other));

    MSG message;
    CHECK(SetTimer(window, 12, 10, tick) == 12 && GetMessageA(&message, window, WM_TIMER, WM_TIMER) == 1);
    CHECK((TIMERPROC)message.lParam == tick && message.wParam == 12);
    DispatchMessageA(&message);
    CHECK(ticks == 1);

    HHOOK handle = SetWindowsHookExW(WH_GETMESSAGE, hook, 0, GetCurrentThreadId());
    CHECK(handle && PostMessageA(window, TASK, 1, 5) && PeekMessageA(&message, 0, TASK, TASK, PM_REMOVE));
    CHECK(hooked == 1 && message.hwnd == window && message.wParam == 1 && message.lParam == 6);
    CHECK(message.message == TASK && message.pt.y == 1234 && DispatchMessageA(&message) == 7);
    CHECK(UnhookWindowsHookEx(handle));
    return 0;
}

static BOOL mouse(const void *at, unsigned size, unsigned header, int x, int y, WORD flags, SHORT delta, DWORD extra) {
    const RAWINPUTHEADER *h = at;
    const RAWMOUSE *m = (const RAWMOUSE *)((const char *)at + header);
    return h->dwType == RIM_TYPEMOUSE && h->dwSize == size && h->hDevice && !m->usFlags && m->lLastX == x &&
           m->lLastY == y && m->usButtonFlags == flags && (SHORT)m->usButtonData == delta &&
           m->ulExtraInformation == extra;
}

// The mouse look of a game.
static int raw(void) {
    RAWINPUTDEVICE device = {1, 2, 0, window}, devices[2];
    RAWINPUT record;
    MSG message;
    UINT size = 0;
    CHECK(SetCursorPos(131, 111) && RegisterRawInputDevices(&device, 1, sizeof device));
    while (PeekMessageA(&message, 0, 0, 0, PM_REMOVE)) DispatchMessageA(&message);
    mouse_event(MOUSEEVENTF_MOVE, 3, -2, 0, 19);
    CHECK(PeekMessageA(&message, window, WM_INPUT, WM_INPUT, PM_REMOVE));
    CHECK(message.wParam == RIM_INPUT && !DispatchMessageA(&message) && input == message.lParam);
    HRAWINPUT handle = (HRAWINPUT)input;
    CHECK(!GetRawInputData(handle, RID_INPUT, 0, &size, HEADER) && size == sizeof record);
    CHECK(!GetRawInputData(handle, RID_HEADER, 0, &size, HEADER) && size == HEADER);
    CHECK(GetRawInputData(handle, RID_INPUT, &record, &size, HEADER) == FAIL &&
          GetLastError() == ERROR_INSUFFICIENT_BUFFER);
    CHECK(GetRawInputData(handle, RID_INPUT, &record, &size, 24) == FAIL && GetLastError() == ERROR_INVALID_PARAMETER);
    struct { RAWINPUT record; DWORD guard[4]; } room;
    memset(&room, 0x5a, sizeof room);
    size = sizeof room;
    CHECK(GetRawInputData(handle, RID_INPUT, &room.record, &size, HEADER) == sizeof record);
    CHECK(mouse(&room.record, sizeof record, HEADER, 3, -2, 0, 0, 19) && room.guard[0] == 0x5a5a5a5a);
    CHECK(room.record.header.wParam == RIM_INPUT);
    memset(&room, 0x5a, sizeof room);
    CHECK(GetRawInputData(handle, RID_HEADER, &room.record, &size, HEADER) == HEADER);
    CHECK(room.record.header.dwSize == sizeof record && room.record.data.mouse.lLastX == 0x5a5a5a5a);

    INPUT packet = {.type = INPUT_MOUSE, .mi = {.dx = -7, .dy = 3, .mouseData = (DWORD)-30, .dwExtraInfo = 21,
                                                .dwFlags = MOUSEEVENTF_MOVE | MOUSEEVENTF_WHEEL}};
    CHECK(SendInput(1, &packet, sizeof packet) == 1);
    CHECK(PeekMessageA(&message, 0, WM_INPUT, WM_INPUT, PM_REMOVE));
    size = sizeof record;
    CHECK(GetRawInputData((HRAWINPUT)message.lParam, RID_INPUT, &record, &size, HEADER) == sizeof record);
    CHECK(mouse(&record, sizeof record, HEADER, -7, 3, RI_MOUSE_WHEEL, -30, 21));

    size = 2;
    CHECK(GetRegisteredRawInputDevices(devices, &size, sizeof *devices) == 1 && size == 1);
    CHECK(devices->hwndTarget == window && devices->usUsagePage == 1 && devices->usUsage == 2);

    // WoW64 leaves the records of this one as the 64-bit system made them, and
    // programs that use it ask whether they run there.
    BOOL wow = FALSE;
    CHECK(IsWow64Process(GetCurrentProcess(), &wow) && wow);
    BOOL(WINAPI *ask)(HANDLE, BOOL *) = (void *)GetProcAddress(GetModuleHandleA("kernel32.dll"), "IsWow64Process");
    wow = FALSE;
    CHECK(ask && ask(GetCurrentProcess(), &wow) && wow);
    static __attribute__((aligned(8))) char records[4 * 48];
    mouse_event(MOUSEEVENTF_MOVE, -15, 6, 0, 31);
    mouse_event(MOUSEEVENTF_MOVE, 11, -8, 0, 32);
    CHECK(!GetRawInputBuffer(0, &size, HEADER) && size == 48);
    CHECK(GetRawInputBuffer((RAWINPUT *)records, &size, 24) == FAIL && GetLastError() == ERROR_INVALID_PARAMETER);
    size = sizeof records;
    CHECK(GetRawInputBuffer((RAWINPUT *)records, &size, HEADER) == 2);
    CHECK(mouse(records, 48, 24, -15, 6, 0, 0, 31) && mouse(records + 48, 48, 24, 11, -8, 0, 0, 32));
    CHECK(!GetRawInputBuffer(0, &size, HEADER) && !size);
    device.dwFlags = RIDEV_REMOVE;
    device.hwndTarget = 0;
    CHECK(RegisterRawInputDevices(&device, 1, sizeof device));
    return 0;
}

static int objects(void) {
    BITMAPINFO info = {.bmiHeader = {.biSize = sizeof(BITMAPINFOHEADER), .biWidth = 5, .biHeight = -3, .biPlanes = 1,
                                     .biBitCount = 32}};
    void *bits = 0;
    HBITMAP section = CreateDIBSection(0, &info, DIB_RGB_COLORS, &bits, 0, 0);
    struct { DIBSECTION section; DWORD guard; } room = {.guard = 0x5a5a5a5a};
    BITMAP *map = &room.section.dsBm;
    CHECK(section && bits && GetObjectA(section, 0, 0) == sizeof(BITMAP));
    CHECK(GetObjectA(section, sizeof(BITMAP), map) == sizeof(BITMAP));
    CHECK(map->bmBits == bits && map->bmWidth == 5 && map->bmHeight == 3 && map->bmWidthBytes == 20);
    CHECK(map->bmPlanes == 1 && map->bmBitsPixel == 32 && !room.section.dsBmih.biSize);
    CHECK(!GetObjectW(section, sizeof(BITMAP) - 1, map));
    memset(map, 0, sizeof *map);
    int size = GetObjectW(section, sizeof room.section, &room.section);
    CHECK(size == sizeof(BITMAP) || (size == sizeof(DIBSECTION) && room.section.dsBmih.biWidth == 5));
    CHECK(map->bmBits == bits && map->bmWidth == 5 && room.guard == 0x5a5a5a5a && DeleteObject(section));
    HDC screen = GetDC(0);
    HBITMAP plain = CreateCompatibleBitmap(screen, 7, 4);
    CHECK(plain && GetObjectA(plain, sizeof *map, map) == sizeof *map && !map->bmBits && map->bmWidth == 7);
    CHECK(DeleteObject(plain) && ReleaseDC(0, screen));
    HBRUSH brush = CreateSolidBrush(0x123456);
    struct { LOGBRUSH brush; DWORD guard; } logical = {.guard = 0x5a5a5a5a};
    CHECK(brush && GetObjectA(brush, 0, 0) == sizeof(LOGBRUSH));
    CHECK(GetObjectA(brush, sizeof logical, &logical) == sizeof(LOGBRUSH) && logical.guard == 0x5a5a5a5a);
    CHECK(logical.brush.lbStyle == BS_SOLID && logical.brush.lbColor == 0x123456 && DeleteObject(brush));

    struct { PROCESS_MEMORY_COUNTERS_EX counters; DWORD guard; } memory;
    PROCESS_MEMORY_COUNTERS_EX *c = &memory.counters;
    for (unsigned k = 0; k < 3; ++k) {
        static const DWORD sizes[] = {40, 44, 48};
        memset(&memory, 0x5a, sizeof memory);
        CHECK(K32GetProcessMemoryInfo(GetCurrentProcess(), (PROCESS_MEMORY_COUNTERS *)c, sizes[k]));
        DWORD used = k ? 44 : 40;
        CHECK(c->cb == used && c->WorkingSetSize > 65536 && c->PeakWorkingSetSize >= c->WorkingSetSize);
        CHECK(c->PagefileUsage > 65536 && c->PeakPagefileUsage >= c->PagefileUsage && !c->QuotaPagedPoolUsage);
        CHECK(c->PrivateUsage == (k ? c->PagefileUsage : 0x5a5a5a5a) && memory.guard == 0x5a5a5a5a);
    }
    CHECK(!K32GetProcessMemoryInfo(GetCurrentProcess(), (PROCESS_MEMORY_COUNTERS *)c, 39) &&
          GetLastError() == ERROR_INSUFFICIENT_BUFFER);

    struct { MODULEINFO info; DWORD guard; } module = {.guard = 0x5a5a5a5a};
    HMODULE self = GetModuleHandleA(0);
    CHECK(K32GetModuleInformation(GetCurrentProcess(), self, &module.info, sizeof module.info));
    const IMAGE_NT_HEADERS32 *nt = (void *)((char *)self + ((IMAGE_DOS_HEADER *)self)->e_lfanew);
    CHECK(module.info.lpBaseOfDll == self && module.info.SizeOfImage == nt->OptionalHeader.SizeOfImage);
    CHECK((char *)module.info.EntryPoint == (char *)self + nt->OptionalHeader.AddressOfEntryPoint);
    CHECK(module.guard == 0x5a5a5a5a);
    CHECK(!K32GetModuleInformation(GetCurrentProcess(), self, &module.info, 11) &&
          GetLastError() == ERROR_INSUFFICIENT_BUFFER);
    struct { HMODULE at[4]; DWORD guard; } list = {.guard = 0x5a5a5a5a};
    DWORD needed = 0;
    CHECK(K32EnumProcessModules(GetCurrentProcess(), list.at, sizeof list.at, &needed) && needed >= 4);
    CHECK(list.at[0] == self && list.guard == 0x5a5a5a5a);
    if (needed >= 8) CHECK(list.at[1] && list.at[1] != self);
    return 0;
}

static int jobs(void) {
    HANDLE job = CreateJobObjectA(0, 0);
    struct { JOBOBJECT_EXTENDED_LIMIT_INFORMATION info; DWORD guard; } limits;
    _Static_assert(sizeof limits.info == 112 && sizeof(JOBOBJECT_BASIC_LIMIT_INFORMATION) == 48, "Win32");
    memset(&limits, 0, sizeof limits);
    limits.info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
    limits.info.BasicLimitInformation.ActiveProcessLimit = 9;
    CHECK(job && SetInformationJobObject(job, JobObjectExtendedLimitInformation, &limits.info, sizeof limits.info));
    CHECK(!SetInformationJobObject(job, JobObjectExtendedLimitInformation, &limits.info, 144) &&
          GetLastError() == ERROR_BAD_LENGTH);
    memset(&limits, 0x5a, sizeof limits);
    DWORD size = 0;
    CHECK(QueryInformationJobObject(job, JobObjectExtendedLimitInformation, &limits.info, sizeof limits.info, &size));
    CHECK(size == sizeof limits.info && limits.guard == 0x5a5a5a5a && !limits.info.PeakJobMemoryUsed);
    CHECK(limits.info.BasicLimitInformation.LimitFlags == JOB_OBJECT_LIMIT_ACTIVE_PROCESS &&
          limits.info.BasicLimitInformation.ActiveProcessLimit == 9 && !limits.info.BasicLimitInformation.Affinity);
    JOBOBJECT_BASIC_LIMIT_INFORMATION basic = {.LimitFlags = JOB_OBJECT_LIMIT_ACTIVE_PROCESS, .ActiveProcessLimit = 3};
    CHECK(SetInformationJobObject(job, JobObjectBasicLimitInformation, &basic, sizeof basic));
    basic.ActiveProcessLimit = 0;
    CHECK(QueryInformationJobObject(job, JobObjectBasicLimitInformation, &basic, sizeof basic, 0));
    CHECK(basic.ActiveProcessLimit == 3 && basic.LimitFlags == JOB_OBJECT_LIMIT_ACTIVE_PROCESS);
    HANDLE port = CreateIoCompletionPort(INVALID_HANDLE_VALUE, 0, 0, 1);
    JOBOBJECT_ASSOCIATE_COMPLETION_PORT association = {(void *)0x4321, port};
    CHECK(SetInformationJobObject(job, JobObjectAssociateCompletionPortInformation, &association, sizeof association));
    CHECK(AssignProcessToJobObject(job, GetCurrentProcess()));
    DWORD message = 0;
    ULONG_PTR key = 0;
    OVERLAPPED *process = 0;
    CHECK(GetQueuedCompletionStatus(port, &message, &key, &process, 1000) && key == 0x4321);
    CHECK(message == JOB_OBJECT_MSG_NEW_PROCESS && (DWORD)process == GetCurrentProcessId());
    struct { JOBOBJECT_BASIC_PROCESS_ID_LIST list; DWORD guard; } members = {.guard = 0x5a5a5a5a};
    CHECK(QueryInformationJobObject(job, JobObjectBasicProcessIdList, &members.list, sizeof members.list, &size));
    CHECK(size == 12 && members.list.NumberOfAssignedProcesses == 1 && members.list.NumberOfProcessIdsInList == 1);
    CHECK(members.list.ProcessIdList[0] == GetCurrentProcessId() && members.guard == 0x5a5a5a5a);
    CHECK(CloseHandle(job) && CloseHandle(port));
    return 0;
}

static int text(void) {
    struct { char text[32]; DWORD guard; } room = {.guard = 0x5a5a5a5a};
    CHECK(wsprintfA(room.text, "%p %Ix %Iu %Id", (void *)0x401000, 0xfffffff0u, 0x80000001u, -5) == 31);
    CHECK(!lstrcmpA(room.text, "00401000 fffffff0 2147483649 -5") && room.guard == 0x5a5a5a5a);
    return 0;
}

uint32_t __stdcall entry(void) {
    int status = procedures(GetModuleHandleA(0));
    if (!status) status = text();
    if (!status) status = raw();
    if (!status) status = objects();
    if (!status) status = jobs();
    ExitProcess(status ? (uint32_t)status : 0x33320006);
}
