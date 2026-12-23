#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>
#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)
#define SDK __declspec(dllimport)
SDK int agsInitialize(int, void *, void **, void *);
SDK int ffxCreateContext(void **, void *, void *);
SDK int slInit(void *, uint64_t);
SDK int slGetFeatureFunction(int, const char *, void **);
SDK int xessD3D12CreateContext(void *, void **);
SDK int GFSDK_SSAO_CreateContext_D3D12(void *, UINT, void *, void **, void *, void *);
SDK DWORD GFSDK_Aftermath_DX12_Initialize(UINT, UINT, void *);
SDK int GrannyVersionsMatch_(int, int, int, int);
SDK void *GrannyReadEntireFileFromMemory(int, const void *);
SDK HRESULT DxcCreateInstance(const GUID *, const GUID *, void **);
SDK HRESULT D3DCreateLinker(void **);
SDK HRESULT D3DLoadModule(const void *, SIZE_T, void **);
SDK HRESULT D3D12GetDebugInterface(const GUID *, void **);
SDK HRESULT D3D12EnableExperimentalFeatures(UINT, const GUID *, void *, UINT *);
SDK HRESULT Direct3DCreate9Ex(UINT, void **);
SDK int SteamAPI_Init(void);
SDK int SteamAPI_IsSteamRunning(void);
SDK int SteamInternal_SteamAPI_Init(const char *, char *);
SDK void *SteamInternal_FindOrCreateUserInterface(int, const char *);
SDK void SteamAPI_Shutdown(void);
SDK void *crs_get_client_id(void);
typedef int (*init_fn)(const void *);
typedef void *(*create_fn)(const void *);
typedef const char *(*describe_fn)(int);
static char message[1024];

uint64_t entry(void) {
    void *obj = (void *)1;
    CHECK(agsInitialize(0, NULL, &obj, NULL) == 5 && !obj);
    obj = (void *)1;
    CHECK(ffxCreateContext(&obj, NULL, NULL) == 4 && !obj);
    CHECK(slInit(NULL, 0) == 6);
    obj = (void *)1;
    CHECK(slGetFeatureFunction(0, "unknown", &obj) == 21 && !obj);
    obj = (void *)1;
    CHECK(xessD3D12CreateContext(NULL, &obj) == -1 && !obj);
    CHECK(xessD3D12CreateContext(NULL, NULL) == -4);
    obj = (void *)1;
    CHECK(GFSDK_SSAO_CreateContext_D3D12(NULL, 0, NULL, &obj, NULL, NULL) == 14 && !obj);
    CHECK(GFSDK_Aftermath_DX12_Initialize(0, 0, 0) == 0xbad00016);
    CHECK(!GrannyVersionsMatch_(1, 0, 0, 0) && !GrannyReadEntireFileFromMemory(0, 0));
    GUID id = {0};
    obj = (void *)1;
    CHECK(DxcCreateInstance(&id, &id, &obj) == E_NOTIMPL && !obj);
    obj = (void *)1;
    CHECK(D3DCreateLinker(&obj) == E_NOTIMPL && !obj);
    CHECK(D3DLoadModule(NULL, 0, &obj) == E_NOTIMPL);
    CHECK((DWORD)D3D12GetDebugInterface(&id, &obj) == 0x887a002d && !obj);
    CHECK(D3D12EnableExperimentalFeatures(0, NULL, NULL, NULL) == E_NOINTERFACE);
    CHECK((DWORD)Direct3DCreate9Ex(32, &obj) == 0x8876086a && !obj);
    CHECK(!SteamAPI_Init() && !SteamAPI_IsSteamRunning());
    CHECK(SteamInternal_SteamAPI_Init(0, message) == 2 && message[0]);
    CHECK(!SteamInternal_FindOrCreateUserInterface(0, "SteamUser021"));
    SteamAPI_Shutdown();
    CHECK(!crs_get_client_id());
    CHECK(!LoadLibraryA("PsPcSdk.dll") && GetLastError() == ERROR_MOD_NOT_FOUND);
    CHECK(!LoadLibraryW(L"libSceNpManager.dll") && GetLastError() == ERROR_MOD_NOT_FOUND);
    HMODULE eos = LoadLibraryA("EOSSDK-Win64-Shipping.dll");
    CHECK(eos);
    init_fn init = (init_fn)(void *)GetProcAddress(eos, "EOS_Initialize");
    create_fn create = (create_fn)(void *)GetProcAddress(eos, "EOS_Platform_Create");
    describe_fn describe = (describe_fn)(void *)GetProcAddress(eos, "EOS_EResult_ToString");
    CHECK(init && create && describe && init(NULL) == 10 && init(&id) == 14 && !create(NULL));
    CHECK(describe(14) && describe(14)[4] == 'N');
    CHECK(FreeLibrary(eos));
    return 0x53444b31;
}
