// Statistics and achievements as a Windows game uses them. tools/check-steam-stats runs it
// against a simulated client and compares what the game and the client saw.
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>

#ifndef VERSION
#define VERSION 12
#endif
#define TEXT2(x) #x
#define TEXT1(x) TEXT2(x)
#define SDK __declspec(dllimport)
// A method of a C++ object. The 32-bit ones take the object in ECX and free the stack.
#ifdef __i386__
#define MEMBER __attribute__((thiscall))
#else
#define MEMBER
#endif
SDK int SteamAPI_Init(void);
SDK int SteamAPI_IsSteamRunning(void);
SDK char SteamAPI_RestartAppIfNecessary(uint32_t);
SDK void *SteamAPI_SteamUserStats_v012(void);
SDK int SteamAPI_GetHSteamUser(void);
SDK int SteamAPI_GetHSteamPipe(void);
SDK void *SteamInternal_FindOrCreateUserInterface(int, const char *);
SDK void SteamAPI_RegisterCallback(void *, int);
SDK void SteamAPI_RegisterCallResult(void *, uint64_t);
SDK void SteamAPI_RunCallbacks(void);
SDK void SteamAPI_ManualDispatch_Init(void);
SDK void SteamAPI_ManualDispatch_RunFrame(int);
SDK char SteamAPI_ManualDispatch_GetNextCallback(int, void *);
SDK void SteamAPI_ManualDispatch_FreeLastCallback(int);
SDK char SteamAPI_ManualDispatch_GetAPICallResult(int, uint64_t, void *, int, int, char *);
SDK void SteamAPI_Shutdown(void);
SDK char SteamAPI_ISteamUserStats_GetStatInt32(void *, const char *, int32_t *);
SDK char SteamAPI_ISteamUserStats_GetStat0(void *, const char *, float *);
SDK const char *SteamAPI_ISteamUserStats_GetAchievementName(void *, uint32_t);
SDK uint64_t SteamAPI_ISteamUserStats_FindLeaderboard(void *, const char *);

typedef struct { uint64_t game; int32_t result; uint32_t user[2]; } Received;
typedef struct { uint64_t game; int32_t result; } Stored;
typedef struct { uint64_t game; char group, name[128]; uint32_t now, limit; } Progress;
typedef struct { uint64_t call; int32_t kind; uint32_t size; } Completed;
_Static_assert(sizeof(Received) == 24 && sizeof(Stored) == 16 && sizeof(Progress) == 152, "Windows layout");

static void say(const char *format, ...) {
    static char line[512];
    va_list args;
    va_start(args, format);
    wvsprintfA(line, format, args);
    va_end(args);
    OutputDebugStringA(line);
}

static void event(int kind, const void *data) {
    if (kind == 1101) {
        const Received *e = data;
        say("received result=%d user=%x%08x", e->result, e->user[1], e->user[0]);
    } else if (kind == 1102) {
        say("stored result=%d", ((const Stored *)data)->result);
    } else if (kind == 1103) {
        const Progress *e = data;
        say("achievement %s %u/%u", e->name, e->now, e->limit);
    } else if (kind == 117) {
        say("connection lost");
    }
}

#ifndef MANUAL
// CCallbackBase. MSVC places the overload with the call result first.
typedef struct Listener { void **table; uint8_t flags; int32_t kind; int size; } Listener;
static void MEMBER run_result(Listener *self, void *data, char failed, uint64_t call) {
    (void)self;
    say("call result failed=%d handle=%x", failed, (uint32_t)(call >> 32));
    if (!failed) event(1101, data);
}
static void MEMBER run(Listener *self, void *data) { event(self->kind, data); }
static int MEMBER size_of(Listener *self) { return self->size; }
static void *table[] = {(void *)run_result, (void *)run, (void *)size_of};
static Listener listeners[] = {
    {table, 0, 0, sizeof(Received)}, {table, 0, 0, sizeof(Stored)},
    {table, 0, 0, sizeof(Progress)}, {table, 0, 0, 1}, {table, 0, 0, sizeof(Received)},
};
#endif

static void pump(void) {
#ifdef MANUAL
    struct { int32_t user, kind; void *data; int32_t size; } message;
    int pipe = SteamAPI_GetHSteamPipe();
    SteamAPI_ManualDispatch_RunFrame(pipe);
    while (SteamAPI_ManualDispatch_GetNextCallback(pipe, &message)) {
        if (message.kind == 703) {
            Completed done = *(Completed *)message.data;
            Received value;
            char failed = 0;
            char ok = SteamAPI_ManualDispatch_GetAPICallResult(pipe, done.call, &value, sizeof(value), done.kind, &failed);
            say("completed size=%u ok=%d failed=%d", done.size, ok, failed);
            if (ok) event(done.kind, &value);
        } else {
            event(message.kind, message.data);
        }
        SteamAPI_ManualDispatch_FreeLastCallback(pipe);
    }
#else
    SteamAPI_RunCallbacks();
#endif
}

static void *stats;
// `slot` counts from version 012. Version 013 has no RequestCurrentStats.
#define METHOD(slot, result, ...) ((result (MEMBER *)(void *, ##__VA_ARGS__))(*(void ***)stats)[(slot) - (VERSION == 13)])

static DWORD WINAPI save(void *unused) {
    (void)unused;
    say("SetAchievement %d", METHOD(7, char, const char *)(stats, "ACH_FIRST"));
    say("StoreStats %d", METHOD(10, char)(stats));
    return 0;
}

uint64_t entry(void) {
    int32_t number = -1;
    float ratio = -1;
    char achieved = 9;
    uint32_t time = 9;
    if (!SteamAPI_Init()) {
        // The game goes on, and nothing claims to be saved.
        say("Steam unavailable");
        SteamAPI_RunCallbacks();
        say("restart %d", SteamAPI_RestartAppIfNecessary(480));
        say("running %d", SteamAPI_IsSteamRunning());
#ifndef __i386__
        say("statistics %d", SteamAPI_SteamUserStats_v012() != NULL);
#endif
        SteamAPI_Shutdown();
        return 0x53544154;
    }
#ifdef MANUAL
    SteamAPI_ManualDispatch_Init();
#else
    SteamAPI_RegisterCallback(&listeners[0], 1101);
    SteamAPI_RegisterCallback(&listeners[1], 1102);
    SteamAPI_RegisterCallback(&listeners[2], 1103);
    SteamAPI_RegisterCallback(&listeners[3], 117);
#endif
    stats = SteamInternal_FindOrCreateUserInterface(SteamAPI_GetHSteamUser(), "STEAMUSERSTATS_INTERFACE_VERSION0" TEXT1(VERSION));
    if (!stats) return __LINE__;
#if VERSION < 13
    say("RequestCurrentStats %d", METHOD(0, char)(stats));
#endif
    pump();
    // Windows places the float overload before the integer one.
    say("GetStat int %d", METHOD(2, char, const char *, int32_t *)(stats, "kills", &number));
    say("kills %d", number);
    say("GetStat float %d", METHOD(1, char, const char *, float *)(stats, "accuracy", &ratio));
    say("accuracy %d%%", (int)(ratio * 100));
    say("GetStat unknown %d", METHOD(2, char, const char *, int32_t *)(stats, "unknown", &number));
    say("count %u", METHOD(14, uint32_t)(stats));
    for (uint32_t i = 0; i < 2; i++) {
        const char *name = METHOD(15, const char *, uint32_t)(stats, i);
        METHOD(9, char, const char *, char *, uint32_t *)(stats, name, &achieved, &time);
        say("%s achieved=%d time=%u", name, achieved, time);
    }
    say("title %s", METHOD(12, const char *, const char *, const char *)(stats, "ACH_FIRST", "name"));

    say("SetStat int %d", METHOD(4, char, const char *, int32_t)(stats, "kills", 5));
    say("SetStat float %d", METHOD(3, char, const char *, float)(stats, "accuracy", 0.75f));
    say("UpdateAvgRateStat %d", METHOD(5, char, const char *, float, double)(stats, "rate", 2.5f, 60.5));
    say("Indicate %d", METHOD(13, char, const char *, uint32_t, uint32_t)(stats, "ACH_FIRST", 3, 10));
    // Games often save from a worker while the main thread waits for the callback.
    HANDLE worker = CreateThread(NULL, 0, save, NULL, 0, NULL);
    WaitForSingleObject(worker, INFINITE);
    CloseHandle(worker);
    pump();

    achieved = 9;
    say("GetAchievement %d", METHOD(6, char, const char *, char *)(stats, "ACH_FIRST", &achieved));
    say("achieved %d", achieved);
#ifndef __i386__
    number = -1;
    say("flat int %d", SteamAPI_ISteamUserStats_GetStatInt32(stats, "kills", &number));
    say("kills %d", number);
    ratio = -1;
    say("flat float %d", SteamAPI_ISteamUserStats_GetStat0(stats, "accuracy", &ratio));
    say("accuracy %d%%", (int)(ratio * 100));
    say("flat name %s", SteamAPI_ISteamUserStats_GetAchievementName(stats, 1));
    say("leaderboard %u", (uint32_t)SteamAPI_ISteamUserStats_FindLeaderboard(stats, "best"));
#endif

    uint64_t call = METHOD(16, uint64_t, uint64_t)(stats, 0x0110000100000001);
    say("RequestUserStats %d", call != 0);
#ifndef MANUAL
    if (call) SteamAPI_RegisterCallResult(&listeners[4], call);
#endif
    pump();
    say("ClearAchievement %d", METHOD(8, char, const char *)(stats, "ACH_OLD"));
    say("ResetAllStats %d", METHOD(21, char, char)(stats, 1));
    say("running %d", SteamAPI_IsSteamRunning());
    SteamAPI_Shutdown();
    return 0x53544154;
}
