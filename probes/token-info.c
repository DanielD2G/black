#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0a00
#include <windows.h>
#include <aclapi.h>
#include <sddl.h>
#include <stddef.h>
#include <stdint.h>

#define CHECK(expr) do { if (!(expr)) return __LINE__; } while (0)

typedef union {
    TOKEN_USER user;
    TOKEN_OWNER owner;
    TOKEN_PRIMARY_GROUP primary;
    TOKEN_GROUPS groups;
    TOKEN_MANDATORY_LABEL integrity;
    BYTE bytes[256];
} INFO;

static int same(const void *a, const void *b, DWORD size) {
    const BYTE *x = a, *y = b;
    for (DWORD i = 0; i < size; i++)
        if (x[i] != y[i]) return 0;
    return 1;
}

uint64_t entry(void) {
    HANDLE token;
    DWORD size, n;
    WCHAR name[32];
    INFO account, result, list;
    TOKEN_TYPE type;
    n = ARRAYSIZE(name);
    CHECK(GetUserNameW(name, &n) && n == 7 && same(name, L"Player", sizeof(L"Player")));
    CHECK(OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &token));
    CHECK(!GetTokenInformation(token, TokenUser, NULL, 0, &size));
    CHECK(GetLastError() == ERROR_INSUFFICIENT_BUFFER && size == sizeof(TOKEN_USER) + 28);
    CHECK(GetTokenInformation(token, TokenUser, &account, size, &n) && n == size);
    SID *sid = account.user.User.Sid;
    CHECK((BYTE *)sid == account.bytes + sizeof(TOKEN_USER) && !account.user.User.Attributes);
    CHECK(sid->Revision == SID_REVISION && sid->SubAuthorityCount == 5);
    CHECK(*GetSidSubAuthority(sid, 0) == SECURITY_NT_NON_UNIQUE && *GetSidSubAuthority(sid, 4) == 1000);

    PSECURITY_DESCRIPTOR base, descriptor;
    EXPLICIT_ACCESSW access;
    CHECK(ConvertStringSecurityDescriptorToSecurityDescriptorW(L"D:", SDDL_REVISION_1, &base, NULL));
    BuildExplicitAccessWithNameW(&access, name, GENERIC_READ, GRANT_ACCESS, NO_INHERITANCE);
    CHECK(BuildSecurityDescriptorW(NULL, NULL, 1, &access, 0, NULL, base, &n, &descriptor) == ERROR_SUCCESS);
    DWORD dacl = ((SECURITY_DESCRIPTOR_RELATIVE *)descriptor)->Dacl;
    CHECK(dacl == sizeof(SECURITY_DESCRIPTOR_RELATIVE) && n == dacl + sizeof(ACL) + 8 + 28);
    ACL *acl = (ACL *)((BYTE *)descriptor + dacl);
    ACCESS_ALLOWED_ACE *ace = (ACCESS_ALLOWED_ACE *)(acl + 1);
    CHECK(acl->AceCount == 1 && same(&ace->SidStart, sid, 28));
    CHECK(!LocalFree(descriptor) && !LocalFree(base));

    CHECK(GetTokenInformation(GetCurrentProcessToken(), TokenOwner, &result, sizeof(result), &n));
    CHECK(n == sizeof(TOKEN_OWNER) + 28 && result.owner.Owner == result.bytes + sizeof(TOKEN_OWNER));
    CHECK(same(result.owner.Owner, sid, 28));
    CHECK(GetTokenInformation(token, TokenPrimaryGroup, &result, sizeof(result), &n));
    SID *group = result.primary.PrimaryGroup;
    CHECK(n == sizeof(TOKEN_PRIMARY_GROUP) + 28 && (BYTE *)group == result.bytes + sizeof(TOKEN_PRIMARY_GROUP));
    CHECK(same(group, sid, 24) && *GetSidSubAuthority(group, 4) == DOMAIN_GROUP_RID_USERS);

    CHECK(!GetTokenInformation(token, TokenGroups, NULL, 0, &size));
    CHECK(GetLastError() == ERROR_INSUFFICIENT_BUFFER && size > 1 && size < sizeof(list));
    list.bytes[0] = list.bytes[size] = 0xcc;
    CHECK(!GetTokenInformation(token, TokenGroups, &list, size - 1, &n));
    CHECK(GetLastError() == ERROR_INSUFFICIENT_BUFFER && n == size && list.bytes[0] == 0xcc);
    SetLastError(0x1234);
    CHECK(GetTokenInformation(token, TokenGroups, &list, size, &n));
    CHECK(GetLastError() == 0x1234 && n == size && list.bytes[size] == 0xcc);
    CHECK(list.groups.GroupCount == 6);
    DWORD offset = offsetof(TOKEN_GROUPS, Groups) + list.groups.GroupCount * sizeof(SID_AND_ATTRIBUTES);
    unsigned found = 0;
    for (DWORD i = 0; i < list.groups.GroupCount; i++) {
        SID_AND_ATTRIBUTES item = list.groups.Groups[i];
        CHECK(item.Attributes == (SE_GROUP_MANDATORY | SE_GROUP_ENABLED_BY_DEFAULT | SE_GROUP_ENABLED));
        CHECK(item.Sid == list.bytes + offset && offset + 8 <= size);
        SID *member = item.Sid;
        DWORD bytes = 8 + 4 * member->SubAuthorityCount;
        CHECK(member->Revision == SID_REVISION && offset + bytes <= size);
        if (bytes == 28 && same(member, group, bytes)) found++;
        offset += bytes;
    }
    CHECK(found == 1 && offset == size);
    CHECK(GetTokenInformation(token, TokenType, &type, sizeof(type), &n) && n == sizeof(type) && type == TokenPrimary);
    CHECK(GetTokenInformation(token, TokenIntegrityLevel, &result, sizeof(result), &n));
    CHECK(n == sizeof(TOKEN_MANDATORY_LABEL) + 12);
    CHECK(result.integrity.Label.Sid == result.bytes + sizeof(TOKEN_MANDATORY_LABEL));
    CHECK(*GetSidSubAuthority(result.integrity.Label.Sid, 0) == SECURITY_MANDATORY_MEDIUM_RID);
    TOKEN_ELEVATION_TYPE elevation;
    CHECK(GetTokenInformation(token, TokenElevationType, &elevation, sizeof(elevation), &n));
    CHECK(n == sizeof(elevation) && elevation == TokenElevationTypeDefault);
    TOKEN_ELEVATION status;
    CHECK(GetTokenInformation(token, TokenElevation, &status, sizeof(status), &n));
    CHECK(n == sizeof(status) && !status.TokenIsElevated);
    DWORD container;
    CHECK(GetTokenInformation(token, TokenIsAppContainer, &container, sizeof(container), &n));
    CHECK(n == sizeof(container) && !container);

    n = 0x1234;
    CHECK(!GetTokenInformation(token, TokenPrivileges, NULL, 0, &n));
    CHECK(GetLastError() == ERROR_INVALID_PARAMETER && n == 0x1234);
    CHECK(CloseHandle(token));
    CHECK(!GetTokenInformation(token, TokenUser, NULL, 0, &n));
    CHECK(GetLastError() == ERROR_INVALID_HANDLE && n == 0x1234);
    return 0x544f4b31;
}
