#define _WIN32_WINNT 0x0a00
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <cpuid.h>
#include <stdint.h>

#define CU HKEY_CURRENT_USER
#define PATH_A "Software\\Black\\Probe"
#define PATH_W L"software\\BLACK\\Probe"
#define VALUE L"Sample"
#ifndef ITERATIONS
#define ITERATIONS 256
#endif
#define TOPOLOGY_SIZE(n) ((48 + 3 * 56) * (n) + 48 + 48 + 80)
static BYTE topology[TOPOLOGY_SIZE(64)] __attribute__((aligned(8)));

static KAFFINITY affinity(DWORD kind, DWORD index, KAFFINITY all) {
    if (kind == RelationProcessorCore) return 1ULL << index;
    if (kind == RelationCache) return 1ULL << (index / 3);
    return all;
}

static DWORD cpu_info(DWORD n) {
    KAFFINITY all = UINT64_MAX >> (64 - n);
    SYSTEM_INFO info;
    GetNativeSystemInfo(&info);
    SYSTEM_INFO guest;
    GetSystemInfo(&guest);
    unsigned a, b, c, d;
    __cpuid_count(0x80000000, 0, a, b, c, d);
    if (a < 0x80000001) return 65;
    __cpuid_count(0x80000001, 0, a, b, c, d);
    if (!(d & (1u << 29))) return 66;
    __cpuid_count(1, 0, a, b, c, d);
    if (info.wProcessorArchitecture != PROCESSOR_ARCHITECTURE_AMD64 ||
        guest.wProcessorArchitecture != info.wProcessorArchitecture ||
        info.dwProcessorType != PROCESSOR_AMD_X8664 || guest.dwProcessorType != info.dwProcessorType ||
        info.wProcessorLevel != ((a >> 8) & 15) || guest.wProcessorLevel != info.wProcessorLevel ||
        n != ((b >> 16) & 255)) return 67;
    WCHAR arch[8];
    if (GetEnvironmentVariableW(L"PROCESSOR_ARCHITECTURE", arch, ARRAYSIZE(arch)) != 5 ||
        arch[0] != 'A' || arch[1] != 'M' || arch[2] != 'D' || arch[3] != '6' ||
        arch[4] != '4' || arch[5]) return 68;
    DWORD_PTR process, system;
    if (info.dwNumberOfProcessors != n || info.dwActiveProcessorMask != all ||
        GetActiveProcessorGroupCount() != 1 || GetMaximumProcessorGroupCount() != 1 ||
        GetActiveProcessorCount(0) != n || GetMaximumProcessorCount(ALL_PROCESSOR_GROUPS) != n ||
        !GetProcessAffinityMask(GetCurrentProcess(), &process, &system) || process != all || system != all)
        return 49;

    DWORD bytes = 0;
    if (GetLogicalProcessorInformationEx(RelationAll, NULL, &bytes) ||
        GetLastError() != ERROR_INSUFFICIENT_BUFFER || bytes != TOPOLOGY_SIZE(n)) return 50;
    SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX *list = (void *)topology;
    topology[0] = 0x7f;
    --bytes;
    if (GetLogicalProcessorInformationEx(RelationAll, list, &bytes) ||
        GetLastError() != ERROR_INSUFFICIENT_BUFFER || bytes != TOPOLOGY_SIZE(n) || topology[0] != 0x7f)
        return 51;
    if (!GetLogicalProcessorInformationEx(RelationAll, list, &bytes)) return 52;
    DWORD seen[5] = {0};
    const DWORD counts[] = {n, 1, 3 * n, 1, 1};
    for (DWORD offset = 0; offset < bytes;) {
        SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX *it = (void *)(topology + offset);
        DWORD kind = it->Relationship;
        if (kind > RelationGroup || !it->Size || it->Size > bytes - offset || seen[kind] >= counts[kind])
            return 53;
        KAFFINITY expected = affinity(kind, seen[kind]++, all);
        switch (kind) {
            case RelationProcessorCore:
            case RelationProcessorPackage:
                if (it->Size != 48 || it->Processor.Flags || it->Processor.GroupCount != 1 ||
                    it->Processor.GroupMask->Mask != expected || it->Processor.GroupMask->Group) return 54;
                break;
            case RelationNumaNode:
                if (it->Size != 48 || it->NumaNode.NodeNumber || it->NumaNode.GroupCount != 1 ||
                    it->NumaNode.GroupMask.Mask != all || it->NumaNode.GroupMask.Group) return 55;
                break;
            case RelationGroup:
                if (it->Size != 80 || it->Group.ActiveGroupCount != 1 || it->Group.MaximumGroupCount != 1 ||
                    it->Group.GroupInfo->MaximumProcessorCount != n || it->Group.GroupInfo->ActiveProcessorCount != n ||
                    it->Group.GroupInfo->ActiveProcessorMask != all) return 56;
                break;
            case RelationCache:
                if (it->Size != 56 || it->Cache.LineSize != 64 || it->Cache.GroupCount != 1 ||
                    it->Cache.GroupMask.Mask != expected || it->Cache.GroupMask.Group ||
                    (it->Cache.Level == 1 ? it->Cache.CacheSize != 32768 : it->Cache.CacheSize != 524288))
                    return 57;
                break;
            default: return 58;
        }
        offset += it->Size;
    }
    for (DWORD k = 0; k <= RelationGroup; k++) {
        if (seen[k] != counts[k]) return 59;
        bytes = sizeof(topology);
        if (!GetLogicalProcessorInformationEx((LOGICAL_PROCESSOR_RELATIONSHIP)k, list, &bytes) ||
            list->Relationship != k || bytes != seen[k] * list->Size) return 60;
        seen[k] = 0;
    }
    if (GetLogicalProcessorInformationEx((LOGICAL_PROCESSOR_RELATIONSHIP)42, list, &bytes) ||
        GetLastError() != ERROR_INVALID_PARAMETER) return 61;
    if (GetLogicalProcessorInformationEx(RelationAll, list, NULL) ||
        GetLastError() != ERROR_INVALID_PARAMETER) return 62;
    bytes = sizeof(topology);
    SYSTEM_LOGICAL_PROCESSOR_INFORMATION *basic = (void *)topology;
    if (!GetLogicalProcessorInformation(basic, &bytes) || bytes != (4 * n + 2) * sizeof(*basic)) return 63;
    for (DWORD i = 0; i < 4 * n + 2; i++) {
        DWORD kind = basic[i].Relationship;
        if (kind > RelationProcessorPackage || seen[kind] >= counts[kind] ||
            basic[i].ProcessorMask != affinity(kind, seen[kind]++, all)) return 64;
    }
    return 0;
}

uint64_t entry(void){
    SYSTEM_INFO info;
    GetSystemInfo(&info);
    DWORD cpus = info.dwNumberOfProcessors;
    if (!cpus || cpus > 64 || info.dwActiveProcessorMask != UINT64_MAX >> (64 - cpus)) return 48;
    HKEY key=NULL,other=NULL;
    DWORD value=42,type=0,size=0,disp=0;
    if(RegOpenKeyExA(CU,PATH_A,0,KEY_READ,&key)!=ERROR_FILE_NOT_FOUND||key)return 1;
    if(RegCreateKeyExW(CU,PATH_W,0,NULL,0,MAXIMUM_ALLOWED,NULL,&key,&disp)||disp!=REG_CREATED_NEW_KEY)return 2;
    if(RegSetValueExW(key,VALUE,0,REG_DWORD,(BYTE*)&value,4))return 3;
    for(unsigned i=0;i<ITERATIONS;i++) {
        size=sizeof(value);value=0;
        if(RegQueryValueExA(key,"SAMPLE",NULL,&type,(BYTE*)&value,&size)||type!=REG_DWORD||size!=4||value!=42)return 4;
        size=sizeof(topology);
        if(!GetLogicalProcessorInformationEx(RelationAll,(void*)topology,&size)||size!=TOPOLOGY_SIZE(cpus))return 5;
    }
#ifdef BENCH_ONLY
    return 42;
#endif
    if(RegCreateKeyExA(CU,PATH_A,0,NULL,REG_OPTION_VOLATILE,KEY_READ,NULL,&other,&disp)||disp!=REG_OPENED_EXISTING_KEY)return 6;
    size=2;value=123;
    if(RegQueryValueExW(other,L"sample",NULL,NULL,(BYTE*)&value,&size)!=ERROR_MORE_DATA||size!=4||value!=123)return 7;
    if(RegGetValueW(other,NULL,VALUE,RRF_RT_REG_DWORD,&type,NULL,&size)||type!=REG_DWORD||size!=4)return 8;
    if(RegDeleteValueW(other,VALUE)!=ERROR_ACCESS_DENIED||RegSetValueExA(other,"x",0,REG_DWORD,(BYTE*)&value,4)!=ERROR_ACCESS_DENIED)return 9;
    HKEY nested=NULL;
    if(RegCreateKeyW(other,L"child",&nested)!=ERROR_ACCESS_DENIED || nested)return 10;
    if(RegOpenKeyExW(other,NULL,0,MAXIMUM_ALLOWED,&nested)||RegDeleteValueA(nested,"sample")!=ERROR_ACCESS_DENIED||RegCloseKey(nested))return 29;
    nested=NULL;
    if(RegCloseKey(other)||RegCloseKey(other)!=ERROR_INVALID_HANDLE)return 11;
    size=4;
    if(RegGetValueA(CU,PATH_A,"Sample",RRF_RT_REG_SZ|RRF_ZEROONFAILURE,NULL,&value,&size)!=ERROR_UNSUPPORTED_TYPE||value)return 12;
    if(RegOpenKeyExW(CU,PATH_W,0,KEY_SET_VALUE,&other))return 13;
    if(RegQueryValueExA(other,"Sample",NULL,NULL,NULL,&size)!=ERROR_ACCESS_DENIED)return 14;
    if(RegCreateKeyA(other,"child",&nested)!=ERROR_ACCESS_DENIED||nested)return 15;
    if(RegDeleteValueA(other,"SAMPLE")||RegDeleteValueW(other,VALUE)!=ERROR_FILE_NOT_FOUND||RegCloseKey(other))return 16;
    const BYTE text[]={'C','a','f',0xe9,0x80,0};
    if(RegSetValueExA(key,"Price",0,REG_SZ,text,sizeof(text)))return 17;
    WCHAR wide[8]={0};size=sizeof(wide);
    if(RegQueryValueExW(key,L"PRICE",NULL,&type,(BYTE*)wide,&size)||type!=REG_SZ||size!=12||wide[3]!=0xe9||wide[4]!=0x20ac||wide[5])return 18;
    if(RegSetValueExW(key,NULL,0,REG_SZ,(BYTE*)wide,size))return 19;
    BYTE narrow[8];size=sizeof(narrow);
    if(RegGetValueA(CU,PATH_A,NULL,RRF_RT_REG_SZ,&type,narrow,&size)||size!=sizeof(text))return 20;
    for(unsigned i=0;i<size;i++)if(narrow[i]!=text[i])return 21;
    if(RegQueryValueExA(key,"Price",NULL,NULL,narrow,NULL)!=ERROR_INVALID_PARAMETER)return 22;
    if(RegSetValueExW(key,VALUE,1,REG_DWORD,(BYTE*)&value,4)!=ERROR_INVALID_PARAMETER)return 23;
    if(RegOpenKeyExW(CU,PATH_W,0,KEY_WOW64_32KEY|KEY_WOW64_64KEY|KEY_READ,&nested)!=ERROR_INVALID_PARAMETER)return 24;
    if(RegCreateKeyW(HKEY_LOCAL_MACHINE,L"SOFTWARE\\Test",&nested)!=ERROR_ACCESS_DENIED||nested)return 25;
    if(RegCloseKey(key)||RegQueryValueExA(key,NULL,NULL,NULL,NULL,&size)!=ERROR_INVALID_HANDLE)return 26;
    if(RegOpenKeyA(CU,"Software\\Black",&key)||RegOpenKeyW(key,L"probe",&other))return 27;
    if(RegCloseKey(other)||RegCloseKey(key)||RegCloseKey(CU))return 28;
    DWORD failed=cpu_info(cpus);
    return failed?failed:42;
}
