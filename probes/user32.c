#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>

static WNDCLASSEXW cls;
static WNDCLASSA ansi;
static DEVMODEW mode;
static MONITORINFOEXW monitor;
static DISPLAY_DEVICEA display;
static unsigned created, destroyed, resized, painted, called, ticks, monitors;
static WNDPROC previous;
static HWND main_window;
static DWORD main_thread;
static const UINT task=WM_APP+2;
static const UINT wake=WM_APP+3;

static LRESULT CALLBACK window_proc(HWND h,UINT msg,WPARAM w,LPARAM l) {
    switch(msg) {
        case WM_NCCREATE: {
            CREATESTRUCTW *info=(CREATESTRUCTW*)l;
            if(!info || !info->lpCreateParams || !IsWindow(h))return FALSE;
            SetWindowLongPtrW(h,GWLP_USERDATA,(LONG_PTR)info->lpCreateParams);
            break;
        }
        case WM_CREATE:
            if(GetWindowLongPtrW(h,GWLP_USERDATA)!=123)return -1;
            created++;
            return 0;
        case WM_SIZE: resized++;break;
        case WM_PAINT: {
            PAINTSTRUCT ps;
            if(BeginPaint(h,&ps)&&EndPaint(h,&ps))painted++;
            return 0;
        }
        case WM_APP+2: called++;return w+l;
        case WM_APP+3: return 1234;
        case WM_DESTROY:
            destroyed++;
            if(h==main_window)PostQuitMessage(42);
            return 0;
    }
    return DefWindowProcW(h,msg,w,l);
}

static LRESULT CALLBACK subclass(HWND h,UINT msg,WPARAM w,LPARAM l) {
    if(msg==task)return 1+CallWindowProcA(previous,h,msg,w,l);
    return CallWindowProcA(previous,h,msg,w,l);
}

static BOOL CALLBACK visit(HMONITOR m,HDC dc,LPRECT r,LPARAM context) {
    if(!dc && context==29 && r->right==1920 && r->bottom==1080 && GetMonitorInfoW(m,(LPMONITORINFO)&monitor))monitors++;
    return TRUE;
}

static VOID CALLBACK tick(HWND h,UINT msg,UINT_PTR id,DWORD time) {
    if(h==main_window && msg==WM_TIMER && id==12 && KillTimer(h,id))ticks++;
}

static DWORD WINAPI worker(void *p) {
    Sleep(2);
    return PostThreadMessageW(main_thread,wake,17,29)?0:1;
}

uint64_t entry(void) {
    HINSTANCE module=GetModuleHandleW(NULL);
    if(!module)return 1;
    main_thread=GetCurrentThreadId();
    mode.dmSize=sizeof(mode);
    if(!EnumDisplaySettingsW(NULL,ENUM_CURRENT_SETTINGS,&mode)||mode.dmPelsWidth!=1920||mode.dmDisplayFrequency!=60)return 2;
    display.cb=sizeof(display);
    if(!EnumDisplayDevicesA(NULL,0,&display,0) || !(display.StateFlags&DISPLAY_DEVICE_PRIMARY_DEVICE))return 3;
    monitor.cbSize=sizeof(monitor);
    if(!EnumDisplayMonitors(0,NULL,visit,29)||monitors!=1||monitor.rcWork.right!=1920)return 4;
    cls.cbSize=sizeof(cls); cls.lpfnWndProc=window_proc; cls.hInstance=module;
    cls.hCursor=LoadCursorW(NULL,MAKEINTRESOURCEW(32512)); cls.lpszClassName=L"BlackProbe";
    cls.cbWndExtra=16;
    ATOM atom=RegisterClassExW(&cls);
    if(!atom||RegisterClassExW(&cls)||GetLastError()!=ERROR_CLASS_ALREADY_EXISTS)return 5;
    if(CreateWindowExW(0,cls.lpszClassName,L"Reject",WS_POPUP,0,0,64,64,NULL,NULL,module,NULL))return 6;
    HWND h=CreateWindowExW(0,MAKEINTRESOURCEW(atom),L"Probe",WS_POPUP,20,30,800,600,NULL,NULL,module,(void*)123);
    main_window=h;
    if(!h || !IsWindow(h)||created!=1 || h==GetDesktopWindow())return 7;
    if(FindWindowA("blackprobe","probe")!=h || !IsWindowUnicode(h))return 8;
    RECT r;
    if(!GetClientRect(h,&r)||r.right!=800||r.bottom!=600)return 9;
    if(!GetWindowRect(h,&r)||r.left!=20||r.top!=30)return 10;
    if(!MonitorFromWindow(h,MONITOR_DEFAULTTONEAREST))return 11;
    if(ShowWindow(h,SW_SHOW)||!IsWindowVisible(h)||GetActiveWindow()!=h||GetFocus()!=h)return 12;
    if(!SetWindowPos(h,0,100,200,1024,768,SWP_NOZORDER) || resized<2)return 13;
    POINT p={10,20};
    if(!ClientToScreen(h,&p)||p.x!=110 ||p.y!=220||!ScreenToClient(h,&p)||p.x!=10||p.y!=20)return 14;
    if(!UpdateWindow(h)||!painted)return 15;
    if(SetWindowLongPtrA(h,0,INT64_C(0x1234567812345678)) || GetWindowLongPtrW(h,0)!=INT64_C(0x1234567812345678))return 16;
    if(SendMessageW(h,task,11,31)!=42 ||called!=1)return 17;
    previous=(WNDPROC)SetWindowLongPtrA(h,GWLP_WNDPROC,(LONG_PTR)subclass);
    if(!previous||SendMessageA(h,task,11,30)!=42)return 18;
    if(!PostMessageW(h,task,19,22))return 19;
    MSG msg;
    if(!PeekMessageA(&msg,h,task,task,PM_NOREMOVE) || !PeekMessageW(&msg,h,task,task,PM_REMOVE))return 20;
    if(DispatchMessageA(&msg)!=42||called!=3||PeekMessageW(&msg,h,task,task,PM_REMOVE))return 21;
#ifdef PUMP_BENCH
    for (unsigned i=0;i<32768;i++) {
        if (PeekMessageW(&msg,NULL,0,0,PM_REMOVE))return 31;
    }
    return DestroyWindow(h) && UnregisterClassW(cls.lpszClassName,module)?42:32;
#endif
    if(!SetTimer(h,12,10,tick))return 22;
    if(GetMessageW(&msg,h,WM_TIMER,WM_TIMER)!=1)return 23;
    DispatchMessageW(&msg);
    if(ticks!=1)return 24;
    HANDLE thread=CreateThread(0,0,worker,0,0,NULL);
    if(!thread || GetMessageW(&msg,(HWND)-1,wake,wake)!=1 || msg.wParam!=17 || msg.lParam!=29)return 25;
    if(WaitForSingleObject(thread,1000)!=WAIT_OBJECT_0 || !CloseHandle(thread))return 26;
    ansi.hInstance=module;ansi.lpfnWndProc=window_proc;ansi.lpszClassName="Narrow";
    if(!RegisterClassA(&ansi))return 27;
    HWND other=CreateWindowExA(0,"Narrow","hidden",0,0,0,32,32,NULL,NULL,module,(void*)123);
    if(!other||IsWindowUnicode(other)||!DestroyWindow(other)||!UnregisterClassA("Narrow",module))return 28;
    if(!DestroyWindow(h)||IsWindow(h)||destroyed!=2||!UnregisterClassW(cls.lpszClassName,module))return 29;
    if(GetMessageW(&msg,NULL,0,0)!=0||msg.message!=WM_QUIT)return 30;
    return msg.wParam;
}
