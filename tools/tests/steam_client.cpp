// A simulated Steam client for tools/check-steam-stats. It records each call that reaches
// it and answers from memory. It only knows invented achievements and an invented user.
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <deque>
#include <map>
#include <string>
#include <utility>
#include <vector>

#define API extern "C" __attribute__((visibility("default")))
#define FILL(n) virtual uint64_t fill##n() { log("unexpected slot %d", n); return 0; }

static const uint64_t USER = 0x0110000100000001;
static const int PIPE = 7, HUSER = 3;
static const uint64_t CALL = 0x123400000001;

template <class... T> static void log(const char *format, T... values) {
    static FILE *file = fopen(getenv("FAKE_STEAM_LOG"), "a");
    fprintf(file, format, values...);
    fputc('\n', file);
    fflush(file);
}
static void log(const char *text) { log("%s", text); }
static bool mode(const char *name) {
    const char *value = getenv("FAKE_STEAM_MODE");
    return value && !strcmp(value, name);
}

struct Event { int kind; std::vector<uint8_t> data; };
static std::deque<Event> events;
static std::map<std::string, int32_t> integers = {{"kills", 3}};
static std::map<std::string, float> floats = {{"accuracy", 0.5f}};
static std::map<std::string, uint32_t> unlocked = {{"ACH_OLD", 1000}};
static const char *names[] = {"ACH_OLD", "ACH_FIRST"};
static bool broken;

#pragma pack(push, 4)
struct Received { uint64_t game; int32_t result; uint64_t user; };
struct Stored { uint64_t game; int32_t result; };
struct Progress { uint64_t game; bool group; char name[128]; uint32_t now, limit; };
struct Completed { uint64_t call; int32_t kind; uint32_t size; };
struct ScreenshotReady { uint32_t handle; int32_t result; };
#pragma pack(pop)
static_assert(sizeof(Received) == 20 && sizeof(Stored) == 12 && sizeof(Progress) == 148, "Linux layout");

template <class T> static void send(int kind, const T &value) {
    auto data = reinterpret_cast<const uint8_t *>(&value);
    events.push_back({kind, {data, data + sizeof(T)}});
}
static bool known(const char *name) {
    return !strcmp(name, names[0]) || !strcmp(name, names[1]);
}
static void progress(const char *name, uint32_t now, uint32_t limit) {
    Progress event = {480, false, {}, now, limit};
    strncpy(event.name, name, 127);
    send(1103, event);
}

// The declaration order gives the native table. The compiler keeps overloads in order.
struct Stats {
    virtual bool GetStat(const char *name, int32_t *out) {
        log("GetStat int %s", name);
        if (broken || !integers.count(name)) return false;
        *out = integers[name];
        return true;
    }
    virtual bool GetStat(const char *name, float *out) {
        log("GetStat float %s", name);
        if (broken || !floats.count(name)) return false;
        *out = floats[name];
        return true;
    }
    virtual bool SetStat(const char *name, int32_t value) {
        log("SetStat int %s %d", name, value);
        if (broken || !integers.count(name)) return false;
        integers[name] = value;
        return true;
    }
    virtual bool SetStat(const char *name, float value) {
        log("SetStat float %s %g", name, value);
        if (broken || !floats.count(name)) return false;
        floats[name] = value;
        return true;
    }
    virtual bool UpdateAvgRateStat(const char *name, float count, double seconds) {
        log("UpdateAvgRateStat %s %g %g", name, count, seconds);
        return !broken;
    }
    virtual bool GetAchievement(const char *name, bool *out) {
        log("GetAchievement %s", name);
        if (broken || !known(name)) return false;
        *out = unlocked.count(name);
        return true;
    }
    virtual bool SetAchievement(const char *name) {
        log("SetAchievement %s", name);
        if (broken || !known(name)) return false;
        unlocked.emplace(name, 2000);
        return true;
    }
    virtual bool ClearAchievement(const char *name) { log("ClearAchievement %s", name); return true; }
    virtual bool GetAchievementAndUnlockTime(const char *name, bool *out, uint32_t *time) {
        log("GetAchievementAndUnlockTime %s", name);
        if (broken || !known(name)) return false;
        *out = unlocked.count(name);
        *time = *out ? unlocked[name] : 0;
        return true;
    }
    virtual bool StoreStats() {
        log("StoreStats");
        if (mode("end")) {
            // Steam ends while the game waits for the result.
            int pid = atoi(getenv("BLACK_STEAM_PID"));
            kill(pid, SIGKILL);
            for (int i = 0; i < 2000 && kill(pid, 0) == 0; i++) usleep(1000);
            broken = true;
            events.clear();
            send(117, uint8_t(0));
            return true;
        }
        if (mode("refuse") || broken) return false;
        send(1102, Stored{480, mode("fail") ? 2 : 1});
        if (!mode("fail") && unlocked.count("ACH_FIRST")) progress("ACH_FIRST", 0, 0);
        return true;
    }
    virtual int GetAchievementIcon(const char *name) { log("GetAchievementIcon %s", name); return 5; }
    virtual const char *GetAchievementDisplayAttribute(const char *name, const char *key) {
        log("GetAchievementDisplayAttribute %s %s", name, key);
        return !strcmp(key, "name") ? "Primer logro" : "";
    }
    virtual bool IndicateAchievementProgress(const char *name, uint32_t now, uint32_t limit) {
        log("IndicateAchievementProgress %s %u/%u", name, now, limit);
        if (broken) return false;
        progress(name, now, limit);
        return true;
    }
    virtual uint32_t GetNumAchievements() { log("GetNumAchievements"); return broken ? 0 : 2; }
    virtual const char *GetAchievementName(uint32_t i) {
        log("GetAchievementName %u", i);
        return i < 2 ? names[i] : "";
    }
    virtual uint64_t RequestUserStats(uint64_t user) {
        log("RequestUserStats %s", user == USER ? "same user" : "another user");
        if (broken) return 0;
        send(703, Completed{CALL, 1101, sizeof(Received)});
        return CALL;
    }
    virtual bool GetUserStat(uint64_t, const char *name, int32_t *out) {
        log("GetUserStat int %s", name);
        *out = 11;
        return true;
    }
    virtual bool GetUserStat(uint64_t, const char *name, float *out) {
        log("GetUserStat float %s", name);
        *out = 0.125f;
        return true;
    }
    virtual bool GetUserAchievement(uint64_t, const char *name, bool *out) {
        log("GetUserAchievement %s", name);
        *out = true;
        return true;
    }
    virtual bool GetUserAchievementAndUnlockTime(uint64_t, const char *name, bool *out, uint32_t *time) {
        log("GetUserAchievementAndUnlockTime %s", name);
        *out = true;
        *time = 77;
        return true;
    }
    virtual bool ResetAllStats(bool) { log("ResetAllStats"); return true; }
    FILL(22) FILL(23) FILL(24) FILL(25) FILL(26) FILL(27) FILL(28) FILL(29) FILL(30) FILL(31) FILL(32)
    FILL(33) FILL(34) FILL(35) FILL(36) FILL(37) FILL(38) FILL(39) FILL(40) FILL(41) FILL(42) FILL(43) FILL(44)
};
static bool request() {
    log("RequestCurrentStats");
    if (broken) return false;
    send(1101, Received{480, 1, USER});
    return true;
}
// Versions 011 and 012 place RequestCurrentStats before the methods of 013.
static void *older[45];
static bool request_method(void *) { return request(); }

static Stats stats13;
static void **stats12;

struct Utils {
    FILL(0) FILL(1) FILL(2) FILL(3)
    virtual const char *GetIPCountry() { return nullptr; }
    FILL(5) FILL(6) FILL(7)
    virtual uint32_t GetAppID() { return 480; }
    FILL(9) FILL(10) FILL(11) FILL(12) FILL(13) FILL(14) FILL(15) FILL(16) FILL(17) FILL(18) FILL(19)
    FILL(20) FILL(21)
    virtual const char *GetSteamUILanguage() { return "spanish"; }
} utils;
struct Apps {
    virtual bool BIsSubscribed() { return true; }
    FILL(1) FILL(2) FILL(3) FILL(4) FILL(5)
    virtual bool BIsSubscribedApp(uint32_t app) { return app == 480; }
    FILL(7) FILL(8) FILL(9) FILL(10) FILL(11) FILL(12) FILL(13) FILL(14)
    virtual bool GetCurrentBetaName(char *out, int size) { snprintf(out, size, "public"); return true; }
    FILL(16) FILL(17) FILL(18) FILL(19)
    virtual uint64_t GetAppOwner() { return USER; }
    FILL(21) FILL(22) FILL(23) FILL(24) FILL(25) FILL(26)
    virtual bool BIsSubscribedFromFamilySharing() { return true; }
} apps;
struct Friends18 {
    virtual const char *GetPersonaName() { return "Jugador"; }
    virtual int GetPersonaState() { return 1; }
    FILL(2) FILL(3) FILL(4) FILL(5)
    virtual const char *GetFriendPersonaName(uint64_t id) { return id == USER + 1 ? "Amistad" : nullptr; }
} friends18;
struct Friends17 {
    virtual const char *GetPersonaName() { return "Jugador"; }
    FILL(1)
    virtual int GetPersonaState() { return 1; }
    FILL(3)
    virtual uint64_t GetFriendByIndex(int, int) { return USER + 1; }
    FILL(5) FILL(6)
    virtual const char *GetFriendPersonaName(uint64_t id) { return id == USER + 1 ? "Amistad" : nullptr; }
} friends17;
struct Timeline {
    FILL(0) FILL(1) FILL(2)
    virtual uint64_t AddInstantaneousTimelineEvent(const char *title, const char *text, const char *icon,
                                                   uint32_t priority, float offset, int clip) {
        log("timeline %s|%s|%s %u %g %d", title, text, icon, priority, offset, clip);
        return 41;
    }
} timeline;
// Games go without Steam Input, so no call may reach it.
struct Input { FILL(0) FILL(1) FILL(2) FILL(3) FILL(4) FILL(5) FILL(6) } input;
struct Screenshots {
    bool hooked = false;
    virtual uint32_t WriteScreenshot(const uint8_t *rgb, uint32_t size, int width, int height) {
        log("WriteScreenshot %dx%d size=%u first=%d,%d,%d", width, height, size, rgb[0], rgb[1], rgb[2]);
        if (!mode("library")) return 0;
        send(2301, ScreenshotReady{77, 1});
        return 77;
    }
    FILL(1) FILL(2)
    virtual void HookScreenshots(bool on) { hooked = on; }
    FILL(4) FILL(5) FILL(6)
    virtual bool IsScreenshotsHooked() { return hooked; }
} screenshots;
struct User {
    virtual int GetHSteamUser() { return HUSER; }
    virtual bool BLoggedOn() { return !broken; }
    virtual uint64_t GetSteamID() { return USER; }
} user;

// The answer of a call for a program that asks a method for it.
static bool answer(uint64_t call, void *data, int size, int kind, bool *failed) {
    log("GetAPICallResult kind=%d size=%d", kind, size);
    if (mode("lost") || broken || call != CALL || kind != 1101 || size != sizeof(Received)) return false;
    *failed = false;
    Received value = {480, 1, USER};
    memcpy(data, &value, sizeof(value));
    return true;
}
struct Utils9 {
    FILL(0) FILL(1) FILL(2) FILL(3) FILL(4) FILL(5) FILL(6) FILL(7) FILL(8) FILL(9) FILL(10)
    virtual bool IsAPICallCompleted(uint64_t call, bool *failed) { *failed = false; return call == CALL; }
    FILL(12)
    virtual bool GetAPICallResult(uint64_t call, void *data, int size, int kind, bool *failed) {
        return answer(call, data, size, kind, failed);
    }
} utils9;

// Interfaces that only the 32-bit programs use. They say which method was called.
struct Other { void **table; const char *version; };
template <int SLOT> static uint64_t other(Other *self) {
    log("%s %d", self->version, SLOT);
    return 1;
}
template <int... SLOTS> static void **others(std::integer_sequence<int, SLOTS...>) {
    static void *table[] = {reinterpret_cast<void *>(other<SLOTS>)...};
    return table;
}

static void *interface(const char *version) {
    for (const char *name : {"STEAMREMOTESTORAGE_INTERFACE_VERSION014", "STEAMUGC_INTERFACE_VERSION010",
                             "STEAMINVENTORY_INTERFACE_V002", "STEAMSCREENSHOTS_INTERFACE_VERSION002",
                             "SteamFriends015", "SteamInput006", "STEAMUNIFIEDMESSAGES_INTERFACE_VERSION001",
                             "SteamGameServer012"}) {
        if (!strcmp(version, name)) return new Other{others(std::make_integer_sequence<int, 100>()), name};
    }
    if (!strcmp(version, "SteamUser018") || !strcmp(version, "SteamUser020")) return &user;
    if (!strcmp(version, "STEAMUSERSTATS_INTERFACE_VERSION013")) {
        send(1101, Received{480, 1, USER});
        return &stats13;
    }
    if (!strcmp(version, "STEAMUSERSTATS_INTERFACE_VERSION012") || !strcmp(version, "STEAMUSERSTATS_INTERFACE_VERSION011")) {
        older[0] = reinterpret_cast<void *>(request_method);
        memcpy(older + 1, *reinterpret_cast<void ***>(&stats13), 44 * sizeof(void *));
        stats12 = older;
        return &stats12;
    }
    if (!strcmp(version, "SteamUser023")) return &user;
    if (!strncmp(version, "STEAMAPPS", 9)) return &apps;
    if (!strcmp(version, "SteamFriends018")) return &friends18;
    if (!strcmp(version, "SteamFriends017")) return &friends17;
    if (!strcmp(version, "SteamInput007") || !strcmp(version, "SteamController008")) return &input;
    if (!strcmp(version, "STEAMTIMELINE_INTERFACE_V004")) return &timeline;
    if (!strcmp(version, "STEAMSCREENSHOTS_INTERFACE_VERSION003")) return &screenshots;
    log("no interface %s", version);
    return nullptr;
}

struct Client {
    virtual int CreateSteamPipe() { return PIPE; }
    virtual bool BReleaseSteamPipe(int) { log("release pipe"); return true; }
    virtual int ConnectToGlobalUser(int) { return HUSER; }
    FILL(3)
    virtual void ReleaseUser(int, int) { log("release user"); }
    virtual void *GetISteamUser(int, int, const char *version) { return interface(version); }
    FILL(6) FILL(7)
    virtual void *GetISteamFriends(int, int, const char *version) { return interface(version); }
    virtual void *GetISteamUtils(int, const char *version) {
        return strcmp(version, "SteamUtils009") ? static_cast<void *>(&utils) : &utils9;
    }
    FILL(10) FILL(11)
    virtual void *GetISteamGenericInterface(int, int, const char *version) { return interface(version); }
    FILL(13) FILL(14)
    virtual void *GetISteamApps(int, int, const char *version) { return interface(version); }
    FILL(16) FILL(17) FILL(18)
    virtual void RunFrame() {}
} client;

struct Message { int32_t user, kind; const uint8_t *data; int32_t size; };

API void *CreateInterface(const char *version, int *) {
    return strcmp(version, "SteamClient023") && strcmp(version, "SteamClient017") ? nullptr : &client;
}
API bool Steam_BGetCallback(int, Message *out, uint64_t *) {
    if (events.empty()) return false;
    const Event &event = events.front();
    *out = {HUSER, event.kind, event.data.data(), int32_t(event.data.size())};
    return true;
}
API void Steam_FreeLastCallback(int) {
    if (events.empty()) log("free without a callback");
    else events.pop_front();
}
API bool Steam_GetAPICallResult(int, uint64_t call, void *data, int size, int kind, bool *failed) {
    return answer(call, data, size, kind, failed);
}
API void Steam_ReleaseThreadLocalMemory(int) {}
