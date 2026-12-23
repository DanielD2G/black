#define _WIN32_WINNT 0x0602
#include <stdint.h>
#include <windows.h>

static HANDLE gate, permits, lock, progress;
static CRITICAL_SECTION section;
static SRWLOCK shared;
static volatile DWORD stage;
static CONDITION_VARIABLE condition;

static DWORD WINAPI notify(void *arg) {
    EnterCriticalSection(&section);
    stage = 5;
    WakeConditionVariable(&condition);
    LeaveCriticalSection(&section);
    return 0;
}

static DWORD WINAPI worker(void *arg) {
    HANDLE handles[] = {gate,permits};
    if (WaitForMultipleObjectsEx(2,handles,TRUE,INFINITE,FALSE) != WAIT_OBJECT_0) return 1;
    if (TryEnterCriticalSection(&section)) return 2;
    stage = 1;
    if (!SetEvent(progress)) return 6;
    EnterCriticalSection(&section);
    LeaveCriticalSection(&section);
    if (TryAcquireSRWLockExclusive(&shared)) return 3;
    stage = 2;
    if (!SetEvent(progress)) return 6;
    AcquireSRWLockExclusive(&shared);
    ReleaseSRWLockExclusive(&shared);
    if (ReleaseMutex(lock) || GetLastError()!=ERROR_NOT_OWNER) return 4;
    stage = 3;
    if (!SetEvent(progress)) return 6;
    if (WaitForSingleObject(lock,INFINITE) != WAIT_OBJECT_0) return 5;
    stage = 4;
    return 0;
}

static DWORD WINAPI address_waiter(void *unused) {
    (void)unused;
    DWORD expected=5;
    if (!SetEvent(progress)) return 2;
    if (!WaitOnAddress(&stage,&expected,sizeof(expected),2000)) return 1;
    stage=7;
    return 0;
}

uint64_t entry(void) {
    gate = CreateEventExW(NULL,L"ready",0,EVENT_ALL_ACCESS);
    HANDLE other = OpenEventA(EVENT_ALL_ACCESS,FALSE,"ready");
    if (!gate || !other || gate==other) return 1;
    if (CreateSemaphoreA(NULL,0,1,"ready") || GetLastError()!=ERROR_INVALID_HANDLE) return 2;
    if (!SetEvent(other) || WaitForSingleObject(gate,0)!=WAIT_OBJECT_0) return 3;
    if (WaitForSingleObjectEx(other,0,FALSE)!=WAIT_TIMEOUT) return 4;
    if (!CloseHandle(other)) return 5;
    permits = CreateSemaphoreExW(NULL,0,2,L"permits",0,SEMAPHORE_ALL_ACCESS);
    HANDLE copy = CreateSemaphoreA(NULL,1,9,"permits");
    if (!copy || !permits || GetLastError()!=ERROR_ALREADY_EXISTS) return 6;
    LONG before=-1;
    if (!ReleaseSemaphore(copy,2,&before) || before!=0) return 7;
    if (ReleaseSemaphore(permits,1,&before) || GetLastError()!=ERROR_TOO_MANY_POSTS) return 8;
    if (!CloseHandle(copy)) return 9;
    HANDLE handles[] = {gate,permits};
    if (WaitForMultipleObjects(2,handles,TRUE,0)!=WAIT_TIMEOUT) return 10;
    if (WaitForMultipleObjects(2,handles,FALSE,0)!=WAIT_OBJECT_0+1) return 11;
    if (WaitForSingleObject(permits,0)!=WAIT_OBJECT_0 || WaitForSingleObject(permits,0)!=WAIT_TIMEOUT) return 12;
    lock=CreateMutexA(NULL,TRUE,NULL);
    if (!lock || WaitForSingleObject(lock,0)!=WAIT_OBJECT_0 || !ReleaseMutex(lock)) return 13;
    InitializeCriticalSection(&section);
    InitializeSRWLock(&shared);
    EnterCriticalSection(&section);
    AcquireSRWLockShared(&shared);
    progress=CreateEventW(NULL,FALSE,FALSE,NULL);
    if (!progress) return 35;
    HANDLE thread=CreateThread(NULL,0,worker,NULL,0,NULL);
    if (!thread || stage!=0) return 14;
    if (!ReleaseSemaphore(permits,1,NULL)) return 15;
    Sleep(0);
    if (stage!=0 || !SetEvent(gate)) return 16;
    if (WaitForSingleObject(progress, 2000) || stage!=1) return 17;
    LeaveCriticalSection(&section);
    if (WaitForSingleObject(progress, 2000) || stage!=2) return 18;
    ReleaseSRWLockShared(&shared);
    if (WaitForSingleObject(progress, 2000) || stage!=3 || !ReleaseMutex(lock)) return 19;
    if (WaitForSingleObject(thread,INFINITE)!=WAIT_OBJECT_0 || stage!=4) return 20;
    if (WaitForSingleObject(lock,0)!=WAIT_ABANDONED || !ReleaseMutex(lock)) return 21;
    if (WaitForSingleObject(permits,2)!=WAIT_TIMEOUT) return 22;
    if (!CloseHandle(thread) || !CloseHandle(lock) || !CloseHandle(gate) || !CloseHandle(permits)) return 23;
    if (OpenSemaphoreW(SEMAPHORE_ALL_ACCESS,FALSE,L"permits") || GetLastError()!=ERROR_FILE_NOT_FOUND) return 24;
    InitializeConditionVariable(&condition);
    EnterCriticalSection(&section);
    if (SleepConditionVariableCS(&condition,&section,1) || GetLastError()!=ERROR_TIMEOUT) return 25;
    thread=CreateThread(NULL,0,notify,NULL,0,NULL);
    if (!thread || !SleepConditionVariableCS(&condition,&section,2000) || stage!=5) return 26;
    LeaveCriticalSection(&section);
    if (WaitForSingleObject(thread,INFINITE)!=WAIT_OBJECT_0 || !CloseHandle(thread)) return 27;
    AcquireSRWLockShared(&shared);
    if (SleepConditionVariableSRW(&condition,&shared,0,CONDITION_VARIABLE_LOCKMODE_SHARED)
        || GetLastError()!=ERROR_TIMEOUT) return 28;
    ReleaseSRWLockShared(&shared);
    DeleteCriticalSection(&section);
    DWORD compare=stage;
    if (WaitOnAddress(&stage,&compare,3,0) || GetLastError()!=ERROR_INVALID_PARAMETER) return 29;
    if (WaitOnAddress(&stage,&compare,4,0) || GetLastError()!=ERROR_TIMEOUT) return 30;
    if (WaitOnAddress(&stage,&compare,4,2) || GetLastError()!=ERROR_TIMEOUT) return 31;
    compare=0;
    if (!WaitOnAddress(&stage,&compare,4,INFINITE)) return 32;
    thread=CreateThread(NULL,0,address_waiter,NULL,0,NULL);
    if (!thread) return 33;
    if (WaitForSingleObject(progress, 2000) || !CloseHandle(progress)) return 36;
    stage=6;
    WakeByAddressSingle((PVOID)&stage);
    if (WaitForSingleObject(thread,2000)!=WAIT_OBJECT_0 || !CloseHandle(thread) || stage!=7) return 34;
    WakeByAddressAll((PVOID)&stage);
    return 42;
}
