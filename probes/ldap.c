#define WIN32_LEAN_AND_MEAN
#include <winsock2.h>
#include <windows.h>
#include <winldap.h>
#include <stdint.h>
#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)

uint64_t entry(void) {
    HMODULE dll=LoadLibraryA("wldap32.dll");
    union { FARPROC proc; LDAP *(LDAPAPI *init)(PCHAR,ULONG); } open;
    CHECK(dll);
    open.proc=GetProcAddress(dll,MAKEINTRESOURCEA(143));
    CHECK(open.proc);
    LDAP *ld=open.init("test.invalid",LDAP_PORT);
    ULONG v=LDAP_VERSION3;
    CHECK(ld && ldap_set_option(ld,LDAP_OPT_PROTOCOL_VERSION,&v)==LDAP_SUCCESS);
    CHECK(ldap_simple_bind_sA(ld,NULL,NULL)==LDAP_SERVER_DOWN);
    CHECK(LdapGetLastError()==LDAP_SERVER_DOWN && ldap_err2stringA(LDAP_SERVER_DOWN)[0]=='S');
    LDAPMessage *msg=(LDAPMessage *)(UINT_PTR)1;
    CHECK(ldap_search_sA(ld,NULL,LDAP_SCOPE_BASE,"(cn=*)",NULL,0,&msg)==LDAP_SERVER_DOWN && !msg);
    CHECK(!ldap_unbind_s(ld));
    return 0x4c444150;
}
