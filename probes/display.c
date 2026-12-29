#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0a00
#include <windows.h>
#include <stdint.h>

static DISPLAYCONFIG_MODE_INFO modes[2];
static DISPLAYCONFIG_PATH_INFO path;
static DISPLAYCONFIG_SOURCE_DEVICE_NAME source;
static DISPLAYCONFIG_TARGET_DEVICE_NAME target;
static DISPLAYCONFIG_TARGET_PREFERRED_MODE preferred;
static DWORD main_id;

static DWORD WINAPI post(void *param){
    Sleep(2);
    return PostThreadMessageW(main_id,WM_APP+2,21,42)?0:1;
}

uint64_t entry(void) {
    UINT32 n,m;
    if(GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS,&n,&m)||n!=1||m!=2)return 1;
    m=1;
    if(QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS,&n,&path,&m,modes,NULL)!=ERROR_INSUFFICIENT_BUFFER)return 2;
    m=2;
    if(QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS,&n,&path,&m,modes,NULL))return 3;
    if(!(path.flags&DISPLAYCONFIG_PATH_ACTIVE)||path.sourceInfo.modeInfoIdx!=0||path.targetInfo.modeInfoIdx!=1)return 4;
    if(modes[0].infoType!=DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE || modes[0].sourceMode.width!=1920 || modes[0].sourceMode.height!=1080)return 5;
    if(modes[1].infoType!=DISPLAYCONFIG_MODE_INFO_TYPE_TARGET || modes[1].targetMode.targetVideoSignalInfo.vSyncFreq.Numerator!=60)return 6;
    source.header.type=DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
    source.header.size=sizeof(source);
    source.header.adapterId=path.sourceInfo.adapterId;
    source.header.id=path.sourceInfo.id;
    if(DisplayConfigGetDeviceInfo(&source.header) || source.viewGdiDeviceName[4]!='D')return 7;
    target.header.type=DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
    target.header.size=sizeof(target);
    target.header.adapterId=path.targetInfo.adapterId;
    target.header.id=path.targetInfo.id;
    if(DisplayConfigGetDeviceInfo(&target.header) || target.monitorFriendlyDeviceName[0]!='B') return 8;
    preferred.header.type=DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_PREFERRED_MODE;
    preferred.header.size=sizeof(preferred);
    preferred.header.adapterId=path.targetInfo.adapterId;
    preferred.header.id=path.targetInfo.id;
    if(DisplayConfigGetDeviceInfo(&preferred.header)||preferred.width!=1920||preferred.height!=1080)return 9;
    main_id=GetCurrentThreadId();
    MSG msg;
    if(MsgWaitForMultipleObjects(0,NULL,FALSE,0,QS_ALLINPUT)!=WAIT_TIMEOUT)return 10;
    HANDLE e=CreateEventW(NULL,FALSE,TRUE,NULL);
    if(!e||MsgWaitForMultipleObjects(1,&e,TRUE,0,QS_POSTMESSAGE)!=WAIT_TIMEOUT)return 11;
    if(!PostThreadMessageW(main_id,WM_APP+1,12,30))return 12;
    if(MsgWaitForMultipleObjects(1,&e,TRUE,0,QS_POSTMESSAGE)!=WAIT_OBJECT_0)return 13;
    if(WaitForSingleObject(e,0)!=WAIT_TIMEOUT)return 14;
    if(!PeekMessageW(&msg,NULL,0,0,PM_NOREMOVE))return 15;
    if(MsgWaitForMultipleObjects(1,&e,FALSE,0,QS_POSTMESSAGE)!=WAIT_TIMEOUT)return 16;
    if(MsgWaitForMultipleObjectsEx(1,&e,0,QS_POSTMESSAGE,MWMO_INPUTAVAILABLE)!=WAIT_OBJECT_0+1)return 17;
    if(!PeekMessageW(&msg,NULL,0,0,PM_REMOVE)||msg.wParam+msg.lParam!=42)return 18;
    HANDLE t=CreateThread(NULL,0,post,NULL,0,NULL);
    if(!t||MsgWaitForMultipleObjects(1,&e,FALSE,1000,QS_POSTMESSAGE)!=WAIT_OBJECT_0+1)return 19;
    if(!GetMessageW(&msg,NULL,0,0)||msg.lParam!=42 || WaitForSingleObject(t,1000)!=WAIT_OBJECT_0)return 20;
    UINT_PTR timer=SetTimer(NULL,0,10,NULL);
    if(!timer || MsgWaitForMultipleObjects(1,&e,FALSE,1000,QS_TIMER)!=WAIT_OBJECT_0+1)return 21;
    if(!(GetQueueStatus(QS_TIMER)>>16 & QS_TIMER) || !PeekMessageW(&msg,NULL,0,0,PM_REMOVE)||msg.message!=WM_TIMER)return 22;
    if(!KillTimer(NULL,timer)||!CloseHandle(t)||!CloseHandle(e))return 23;
    return 42;
}
