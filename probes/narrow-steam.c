// What a 32-bit program does with Steam apart from its statistics: files in the cloud, things
// that belong to the account, asynchronous calls, and the functions in C of every SDK.
// tools/check-steam-stats runs it against a simulated client.
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>

#define SDK __declspec(dllimport)
#define STATS "STEAMUSERSTATS_INTERFACE_VERSION011"
SDK int SteamAPI_Init(void);
SDK int SteamAPI_InitSafe(void);
SDK void SteamAPI_Shutdown(void);
SDK int SteamAPI_GetHSteamUser(void);
SDK int SteamAPI_GetHSteamPipe(void);
SDK void *SteamInternal_FindOrCreateUserInterface(int, const char *);
SDK void *SteamInternal_CreateInterface(const char *);
SDK void *SteamAPI_ISteamClient_GetISteamUtils(void *, int, const char *);
SDK void *SteamAPI_SteamUser_v020(void);
SDK char SteamAPI_ISteamUser_BLoggedOn(void *);
SDK uint64_t SteamAPI_ISteamUser_GetSteamID(void *);
SDK void *SteamAPI_SteamFriends_v017(void);
SDK uint64_t SteamAPI_ISteamFriends_GetFriendByIndex(void *, int, int);
SDK const char *SteamAPI_ISteamFriends_GetFriendPersonaName(void *, uint64_t);
SDK void *SteamAPI_SteamUserStats_v011(void);
SDK char SteamAPI_ISteamUserStats_GetStatInt32(void *, const char *, int32_t *);
SDK char SteamAPI_ISteamUserStats_GetStat0(void *, const char *, float *);
SDK char SteamAPI_ISteamUserStats_SetStatFloat(void *, const char *, float);
SDK const char *SteamAPI_ISteamUserStats_GetAchievementName(void *, uint32_t);
SDK uint64_t SteamAPI_ISteamUserStats_RequestUserStats(void *, uint64_t);
SDK void *SteamAPI_SteamInput_v006(void);
// The compiler of Windows returns two bytes in EAX, and takes the place for more before the object.
SDK uint32_t SteamAPI_ISteamInput_GetDigitalActionData(void *, uint64_t, uint64_t);
SDK void *SteamAPI_ISteamInput_GetAnalogActionData(void *, void *, uint64_t, uint64_t);
// SDK 1.36 and earlier, with the versions in the library of the game.
SDK void *SteamClient(void);
SDK void *SteamUser(void);
SDK void *SteamUserStats(void);
SDK void *SteamVideo(void);

typedef struct { uint64_t game; int32_t result; uint32_t user[2]; } Received;
_Static_assert(sizeof(Received) == 24, "Windows layout");

static void say(const char *format, ...) {
    static char line[512];
    va_list args;
    va_start(args, format);
    wvsprintfA(line, format, args);
    va_end(args);
    OutputDebugStringA(line);
}

// A method takes the object in ECX and frees the stack.
#define METHOD(object, slot, result, ...) \
    ((result (__attribute__((thiscall)) *)(void *, ##__VA_ARGS__))(*(void ***)(object))[slot])

static void *find(const char *version) {
    void *object = SteamInternal_FindOrCreateUserInterface(SteamAPI_GetHSteamUser(), version);
    if (!object) say("no %s", version);
    return object;
}

static unsigned char stick[16];
static void before(void) {
    for (int i = 0; i < 16; i++) stick[i] = 0xee;
}
static void after(const char *how, const void *answer) {
    int set = 0;
    for (int i = 0; i < 13; i++) set |= stick[i];
    say("%s stick %d %d %x", how, answer == stick, set, stick[13]);
}

static void WINAPI warning(int severity, const char *text) { say("warning %d %s", severity, text); }

uint64_t entry(void) {
    if (!SteamAPI_Init()) return __LINE__;
    void *storage = find("STEAMREMOTESTORAGE_INTERFACE_VERSION014");
    void *workshop = find("STEAMUGC_INTERFACE_VERSION010");
    void *inventory = find("STEAMINVENTORY_INTERFACE_V002");
    void *screenshots = find("STEAMSCREENSHOTS_INTERFACE_VERSION002");
    void *friends = find("SteamFriends015");
    void *input = find("SteamInput006");
    void *none = find("SteamInput007");
    void *utils = find("SteamUtils009");
    if (!storage || !workshop || !inventory || !screenshots || !friends || !input || !none || !utils) return __LINE__;

    // What changes the account next to what only reads it.
    int32_t drop = -1;
    say("FileWrite %d", METHOD(storage, 0, char, const char *, const void *, int)(storage, "slot1", "save", 4));
    say("GetFileCount %d", METHOD(storage, 18, int)(storage));
    say("FileDelete %d", METHOD(storage, 6, char, const char *)(storage, "slot1"));
    say("SubscribeItem %d", (int)METHOD(workshop, 55, uint64_t, uint64_t)(workshop, 7));
    say("GetNumSubscribedItems %d", METHOD(workshop, 57, uint32_t)(workshop));
    say("TriggerItemDrop %d", METHOD(inventory, 18, char, int32_t *, int)(inventory, &drop, 5));
    say("GetResultStatus %d", METHOD(inventory, 0, int, int)(inventory, 3));
    say("WriteScreenshot %d", METHOD(screenshots, 0, uint32_t, void *, uint32_t, int, int)(screenshots, stick, 12, 2, 2));
    say("SetPersonaName %d", (int)METHOD(friends, 1, uint64_t, const char *)(friends, "Otro"));

    // Structures of Steam Input, which Black does not have.
    before();
    after("method", METHOD(input, 21, void *, void *, uint64_t, uint64_t)(input, stick, 1, 2));
    say("input %d", METHOD(none, 0, char, char)(none, 0));

    // The answer of an asynchronous call, for a program that waits for it by itself.
    void *stats = SteamAPI_SteamUserStats_v011();
    void *user = SteamAPI_SteamUser_v020();
    if (!stats || stats != find(STATS) || !user) return __LINE__;
    uint64_t id = SteamAPI_ISteamUser_GetSteamID(user);
    say("user %d %x%08x", SteamAPI_ISteamUser_BLoggedOn(user), (uint32_t)(id >> 32), (uint32_t)id);
    uint64_t call = SteamAPI_ISteamUserStats_RequestUserStats(stats, id);
    Received value = {0, 0, {0, 0}};
    char failed = 9;
    say("completed %d", METHOD(utils, 11, char, uint64_t, char *)(utils, call, &failed));
    say("failed %d", failed);
    failed = 9;
    say("answer %d", METHOD(utils, 13, char, uint64_t, void *, int, int, char *)(utils, call, &value, sizeof(value), 1101, &failed));
    say("failed %d result=%d user=%x%08x", failed, value.result, value.user[1], value.user[0]);

    // The functions in C, with the names of older and newer SDKs.
    int32_t number = -1;
    float ratio = -1;
    say("flat int %d", SteamAPI_ISteamUserStats_GetStatInt32(stats, "kills", &number));
    say("kills %d", number);
    say("flat float %d", SteamAPI_ISteamUserStats_GetStat0(stats, "accuracy", &ratio));
    say("accuracy %d%%", (int)(ratio * 100));
    say("flat name %s", SteamAPI_ISteamUserStats_GetAchievementName(stats, 1));
    say("flat write %d", SteamAPI_ISteamUserStats_SetStatFloat(stats, "accuracy", 0.75f));
    void *people = SteamAPI_SteamFriends_v017();
    id = SteamAPI_ISteamFriends_GetFriendByIndex(people, 0, 4);
    say("friend %x%08x %s", (uint32_t)(id >> 32), (uint32_t)id, SteamAPI_ISteamFriends_GetFriendPersonaName(people, id));
    void *pad = SteamAPI_SteamInput_v006();
    say("flat button %x", SteamAPI_ISteamInput_GetDigitalActionData(pad, 1, 2));
    before();
    after("flat", SteamAPI_ISteamInput_GetAnalogActionData(stick, pad, 1, 2));

    // SDK 1.42 and earlier ask the client for the interfaces.
    int pipe = SteamAPI_GetHSteamPipe();
    void *client = SteamInternal_CreateInterface("SteamClient017");
    if (!client) return __LINE__;
    METHOD(client, 21, void, void *)(client, (void *)warning);
    say("client %d", SteamAPI_ISteamClient_GetISteamUtils(client, pipe, "SteamUtils009") == utils);
    user = METHOD(client, 5, void *, int, int, const char *)(client, SteamAPI_GetHSteamUser(), pipe, "SteamUser018");
    say("client user %d", user ? METHOD(user, 1, char)(user) : -1);
    void *messages = METHOD(client, 24, void *, int, int, const char *)(
        client, SteamAPI_GetHSteamUser(), pipe, "STEAMUNIFIEDMESSAGES_INTERFACE_VERSION001");
    say("client messages %d", messages ? METHOD(messages, 3, char, uint64_t)(messages, 9) : -1);
    // The answer is the place for the identifier, also of a user that is not made.
    void *server = METHOD(client, 6, void *, int, int, const char *)(
        client, SteamAPI_GetHSteamUser(), pipe, "SteamGameServer012");
    uint64_t bot = 7;
    say("bot %d", server ? METHOD(server, 25, uint64_t *, uint64_t *)(server, &bot) == &bot : -1);
    say("bot is %d", (int)bot);
    say("old %d %d %d %d", SteamAPI_InitSafe(), SteamClient() == client, SteamUser() == user, SteamUserStats() == stats);
    say("no video %d", SteamVideo() != NULL);
    SteamAPI_Shutdown();
    return 0x53544154;
}
