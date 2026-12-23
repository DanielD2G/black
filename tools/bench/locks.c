// Identical checked work per worker. Exclude thread creation and JIT warmup.
#include <stdint.h>
#include <stdlib.h>
enum { workers = 8, repeats = 65536, warmup = 1024 };
static volatile unsigned value;
static unsigned counts[workers];
#ifdef _WIN32
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#define THREAD DWORD WINAPI
typedef HANDLE Thread;
static HANDLE ready, start, heap;
static SRWLOCK rw;
static CRITICAL_SECTION cs;
static uint64_t now(void) {
    LARGE_INTEGER t;
    QueryPerformanceCounter(&t);
    return t.QuadPart;
}
static void report(uint64_t elapsed) {
    char buf[] = "locks 0000000000000000";
    for (int j=0; j<16; ++j) buf[6+j] = "0123456789abcdef"[(elapsed >> (60-4*j)) & 15];
    OutputDebugStringA(buf);
}
#else
#include <dispatch/dispatch.h>
#include <os/lock.h>
#include <pthread.h>
#include <stdio.h>
#include <time.h>
typedef pthread_t Thread;
#define THREAD void *
static dispatch_semaphore_t ready, start;
static pthread_mutex_t mutex = PTHREAD_MUTEX_INITIALIZER;
static os_unfair_lock cs = OS_UNFAIR_LOCK_INIT;
static pthread_rwlock_t rw = PTHREAD_RWLOCK_INITIALIZER;
static uint64_t now(void) {return clock_gettime_nsec_np(CLOCK_MONOTONIC);}
static void report(uint64_t elapsed) {printf("locks %016llx\n", elapsed);}
#endif

static THREAD run(void *arg) {
    unsigned id = (unsigned)(uintptr_t)arg;
    unsigned count=0, seen=0;
    for (unsigned i=0; i<warmup+repeats; i++) {
        if (i==warmup) {
#ifdef _WIN32
            if (!ReleaseSemaphore(ready,1,NULL) || WaitForSingleObject(start,INFINITE)) return 0;
#else
            dispatch_semaphore_signal(ready);
            dispatch_semaphore_wait(start,DISPATCH_TIME_FOREVER);
#endif
        }
        if (MODE==3 || MODE==4 || MODE==5) {
#ifdef _WIN32
            volatile unsigned *p=MODE==5 ? malloc(64) : HeapAlloc(heap,0,64);
#else
            volatile unsigned *p=malloc(64);
#endif
            if (!p) return 0;
            p[0]=i; p[15]=id;
            if (p[0]!=i || p[15]!=id) return 0;
#ifdef _WIN32
            if (MODE==5) free((void *)p);
            else if (!HeapFree(heap,0,(void *)p)) return 0;
#else
            free((void *)p);
#endif
        } else if (MODE==2 || MODE==6) {
#ifdef _WIN32
            EnterCriticalSection(&cs);
            value++;
            LeaveCriticalSection(&cs);
#else
            if (MODE==6) {
                pthread_mutex_lock(&mutex);
                value++;
                pthread_mutex_unlock(&mutex);
            } else {
                os_unfair_lock_lock(&cs);
                value++;
                os_unfair_lock_unlock(&cs);
            }
#endif
        } else if (MODE==1 && ((i+id)&7)) {
#ifdef _WIN32
            AcquireSRWLockShared(&rw);
            unsigned n=value;
            ReleaseSRWLockShared(&rw);
#else
            pthread_rwlock_rdlock(&rw);
            unsigned n=value;
            pthread_rwlock_unlock(&rw);
#endif
            if (n<seen) return 0;
            seen=n;
        } else {
#ifdef _WIN32
            AcquireSRWLockExclusive(&rw);
            value++;
            ReleaseSRWLockExclusive(&rw);
#else
            pthread_rwlock_wrlock(&rw);
            value++;
            pthread_rwlock_unlock(&rw);
#endif
        }
        count++;
    }
    counts[id]=count;
    return 0;
}

#ifdef _WIN32
DWORD entry(void) {
    ready=CreateSemaphoreW(NULL,0,workers,NULL);
    start=CreateEventW(NULL,TRUE,FALSE,NULL);
    heap=MODE==4 ? GetProcessHeap() : HeapCreate(0,65536,0);
    InitializeCriticalSection(&cs);
    InitializeSRWLock(&rw);
    if (!ready || !start || !heap) return 1;
#else
int main(void) {
    ready=dispatch_semaphore_create(0);
    start=dispatch_semaphore_create(0);
#endif
    Thread threads[workers];
    for (uintptr_t i=0; i<workers; i++) {
#ifdef _WIN32
        threads[i]=CreateThread(NULL,0,run,(void *)i,0,NULL);
        if (!threads[i]) return 2;
#else
        if (pthread_create(&threads[i],NULL,run,(void *)i)) return 2;
#endif
    }
    for (unsigned i=0; i<workers; i++) {
#ifdef _WIN32
        if (WaitForSingleObject(ready,10000)) return 3;
#else
        dispatch_semaphore_wait(ready,DISPATCH_TIME_FOREVER);
#endif
    }
#ifdef _WIN32
    OutputDebugStringA("workers ready");
#else
    fprintf(stderr, "workers ready\n");
#endif
    uint64_t begin=now();
#ifdef _WIN32
    if (!SetEvent(start) || WaitForMultipleObjects(workers,threads,TRUE,30000)) return 4;
#else
    for (unsigned i=0; i<workers; i++) dispatch_semaphore_signal(start);
    for (unsigned i=0; i<workers; i++) pthread_join(threads[i],NULL);
#endif
    uint64_t elapsed=now()-begin;
    for (unsigned i=0; i<workers; i++) if (counts[i]!=warmup+repeats) return 5;
    if (value!=((MODE==3 || MODE==4 || MODE==5) ? 0 : workers*(warmup+repeats)/(MODE==1?8:1))) return 6;
#ifdef _WIN32
    LARGE_INTEGER freq;
    QueryPerformanceFrequency(&freq);
    elapsed=elapsed*1000000000u/freq.QuadPart;
    if (MODE!=4 && !HeapDestroy(heap)) return 7;
#endif
    report(elapsed);
    return 0;
}
