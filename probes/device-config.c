#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0a00
#include <windows.h>
#include <cfgmgr32.h>
#include <setupapi.h>
#include <hidsdi.h>
#include <stdint.h>
#include <initguid.h>
#include <devpkey.h>
#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)
#define PROC(m, name) ((__typeof__(&name))(uintptr_t)GetProcAddress(m,#name))

WINSETUPAPI BOOL WINAPI SetupDiGetDeviceInterfacePropertyW(HDEVINFO, PSP_DEVICE_INTERFACE_DATA,
    const DEVPROPKEY *, DEVPROPTYPE *, PBYTE, DWORD, PDWORD, DWORD);
static DWORD WINAPI change(HCMNOTIFICATION h, void *context, CM_NOTIFY_ACTION action,
                            PCM_NOTIFY_EVENT_DATA data, DWORD size) {
    return h && context && action <= 1 && data && size > 24 ? 0 : 1;
}
static BYTE storage[512] __attribute__((aligned(8)));
static CM_NOTIFY_FILTER filter;
uint64_t entry(void) {
    GUID guid;
    HidD_GetHidGuid(&guid);
    DEVINST root = 0, node = 0;
    CHAR text[200];
    CHECK(CM_Locate_DevNodeA(NULL, NULL, 0) == CR_INVALID_POINTER);
    CHECK(!CM_Locate_DevNodeA(&root, NULL, 0) && root);
    CHECK(CM_Get_Device_IDA(root,text,2,0) == CR_BUFFER_SMALL);
    CHECK(!CM_Get_Device_IDA(root,text,sizeof(text),0) && text[0]=='H' && text[12]==0);
    CHECK(!CM_Locate_DevNodeA(&node,text,0) && node == root);
    CHECK(CM_Get_Parent(&node,root,0) == CR_NO_SUCH_DEVNODE && !node);
    CHECK(CM_Get_Parent(&node,0,0) == CR_INVALID_DEVNODE);
    CHECK(CM_Locate_DevNodeA(&node,"HID\\MISSING\\0",0) == CR_NO_SUCH_DEVNODE && !node);
    HMODULE cfg = LoadLibraryW(L"cfgmgr32.dll");
    __typeof__(&CM_Register_Notification) subscribe = PROC(cfg,CM_Register_Notification);
    __typeof__(&CM_Unregister_Notification) cancel = PROC(cfg,CM_Unregister_Notification);
    HCMNOTIFICATION handle = NULL;
    CHECK(cfg && subscribe && cancel && !GetProcAddress(cfg,"CM_Missing"));
    CHECK(subscribe(&filter,&node,change,&handle) == CR_INVALID_DATA);
    filter.cbSize = sizeof(filter);
    filter.u.DeviceInterface.ClassGuid = guid;
    CHECK(!subscribe(&filter,&node,change,&handle) && handle);
    CHECK(!cancel(handle) && cancel(handle) == CR_INVALID_DATA);
    HMODULE hid = LoadLibraryW(L"hid.dll");
    CHECK(hid && PROC(hid,HidD_SetNumInputBuffers) && PROC(hid,HidD_SetOutputReport) && PROC(hid,HidD_GetIndexedString));
    CHECK(!HidD_SetNumInputBuffers(INVALID_HANDLE_VALUE,16) && GetLastError()==ERROR_INVALID_HANDLE);
    CHECK(!HidD_SetOutputReport(INVALID_HANDLE_VALUE,text,12) && GetLastError()==ERROR_INVALID_HANDLE);
    CHECK(!HidD_GetIndexedString(INVALID_HANDLE_VALUE,1,text,12) && GetLastError()==ERROR_INVALID_HANDLE);
    HDEVINFO set = SetupDiGetClassDevsW(&guid,NULL,NULL,DIGCF_DEVICEINTERFACE|DIGCF_PRESENT);
    SP_DEVICE_INTERFACE_DATA iface = {.cbSize=sizeof(iface)};
    SP_DEVINFO_DATA dev = {.cbSize=sizeof(dev)};
    DWORD n=0, type=0;
    CHECK(set!=INVALID_HANDLE_VALUE);
    CHECK(!SetupDiOpenDeviceInterfaceW(set,NULL,0,&iface) && GetLastError()==ERROR_INVALID_PARAMETER);
    CHECK(!SetupDiOpenDeviceInterfaceW(set,L"missing",0,&iface) && GetLastError()==ERROR_NO_SUCH_DEVICE_INTERFACE);
    CHECK(!SetupDiGetDeviceInterfacePropertyW(set,&iface,&DEVPKEY_DeviceInterface_Enabled,&type,NULL,0,&n,0));
    CHECK(GetLastError()==ERROR_INVALID_PARAMETER);
    CHECK(!SetupDiGetDevicePropertyW(set,&dev,&DEVPKEY_Device_InstanceId,&type,NULL,0,&n,0));
    CHECK(GetLastError()==ERROR_INVALID_PARAMETER);
    if (SetupDiEnumDeviceInterfaces(set,NULL,&guid,0,&iface)) {
        PSP_DEVICE_INTERFACE_DETAIL_DATA_W detail = (void *)storage;
        detail->cbSize = sizeof(*detail);
        CHECK(SetupDiGetDeviceInterfaceDetailW(set,&iface,detail,sizeof(storage),&n,&dev));
        CHECK(SetupDiOpenDeviceInterfaceW(set,detail->DevicePath,0,&iface));
        CHECK(!SetupDiGetDeviceInterfacePropertyW(set,&iface,&DEVPKEY_DeviceInterface_Enabled,&type,NULL,0,&n,0));
        CHECK(GetLastError()==ERROR_INSUFFICIENT_BUFFER && n==1 && type==DEVPROP_TYPE_BOOLEAN);
        BYTE enabled=0;
        CHECK(SetupDiGetDeviceInterfacePropertyW(set,&iface,&DEVPKEY_DeviceInterface_Enabled,&type,&enabled,1,&n,0));
        CHECK(enabled==0xff && !CM_Get_Device_IDA(dev.DevInst,text,sizeof(text),0));
        CHECK(!CM_Locate_DevNodeA(&node,text,0) && node==dev.DevInst);
        CHECK(!CM_Get_Parent(&node,dev.DevInst,0) && node==root);
        HANDLE file = CreateFileW(detail->DevicePath,0,7,NULL,OPEN_EXISTING,0,NULL);
        CHECK(file!=INVALID_HANDLE_VALUE);
        CHECK(!HidD_SetNumInputBuffers(file,1) && GetLastError()==ERROR_INVALID_PARAMETER);
        CHECK(HidD_SetNumInputBuffers(file,64) && HidD_GetNumInputBuffers(file,&n) && n==64);
        CHECK(CloseHandle(file));
    } else CHECK(GetLastError()==ERROR_NO_MORE_ITEMS);
    CHECK(SetupDiDestroyDeviceInfoList(set));
    CHECK(!SetupDiOpenDeviceInterfaceW(set,L"missing",0,&iface) && GetLastError()==ERROR_INVALID_HANDLE);
    return 0x43464731;
}
