#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0602
#include <windows.h>
#include <winhttp.h>
#include <stdint.h>

#define CHECK(expression) do { if (!(expression)) return __LINE__; } while (0)
#define FAIL(expression, error) do { SetLastError(1234); CHECK(!(expression) && GetLastError() == (error)); } while (0)

uint64_t entry(void) {
    FAIL(WinHttpOpen(NULL, WINHTTP_ACCESS_TYPE_NO_PROXY, NULL, NULL, WINHTTP_FLAG_ASYNC), ERROR_NOT_SUPPORTED);
    HINTERNET s = WinHttpOpen(L"Offline", WINHTTP_ACCESS_TYPE_NO_PROXY, NULL, NULL, 0);
    CHECK(s);
    WINHTTP_CURRENT_USER_IE_PROXY_CONFIG config;
    CHECK(WinHttpGetIEProxyConfigForCurrentUser(&config) && config.fAutoDetect && !config.lpszProxy);
    WINHTTP_AUTOPROXY_OPTIONS options = {0};
    WINHTTP_PROXY_INFO proxy;
    options.dwFlags = WINHTTP_AUTOPROXY_AUTO_DETECT;
    options.dwAutoDetectFlags = WINHTTP_AUTO_DETECT_TYPE_DHCP;
    FAIL(WinHttpGetProxyForUrl(s, L"https://test.invalid", &options, &proxy), ERROR_WINHTTP_AUTODETECTION_FAILED);

    HINTERNET c = WinHttpConnect(s, L"test.invalid", INTERNET_DEFAULT_HTTPS_PORT, 0);
    CHECK(c);
    CHECK(WinHttpSetTimeouts(s, 0, 500, 2000, 3000));
    FAIL(WinHttpSetTimeouts(c, 0, 500, 2000, 3000), ERROR_WINHTTP_INCORRECT_HANDLE_TYPE);
    HINTERNET r = WinHttpOpenRequest(c, L"POST", L"/", NULL, NULL, NULL, WINHTTP_FLAG_SECURE);
    CHECK(r);
    DWORD value = 0, bytes = 0;
    FAIL(WinHttpQueryOption(r, WINHTTP_OPTION_RECEIVE_TIMEOUT, NULL, &bytes), ERROR_INSUFFICIENT_BUFFER);
    CHECK(bytes == 4 && WinHttpQueryOption(r, WINHTTP_OPTION_RECEIVE_TIMEOUT, &value, &bytes) && value == 3000);
    DWORD disable = WINHTTP_DISABLE_KEEP_ALIVE;
    CHECK(WinHttpSetOption(r, WINHTTP_OPTION_DISABLE_FEATURE, &disable, sizeof(disable)));
    CHECK(WinHttpSetTimeouts(r, 0, 1000, 1000, 2500));
    FAIL(WinHttpSetTimeouts(r, 0, 100, 100, -2), ERROR_INVALID_PARAMETER);
    CHECK(WinHttpQueryOption(r, WINHTTP_OPTION_RECEIVE_TIMEOUT, &value, &bytes) && value == 2500);
    CHECK(WinHttpAddRequestHeaders(r, L"X-Test: ok\r\n", -1L, WINHTTP_ADDREQ_FLAG_ADD));
    FAIL(WinHttpAddRequestHeaders(r, L"invalid field", -1L, WINHTTP_ADDREQ_FLAG_ADD), ERROR_WINHTTP_INVALID_HEADER);
    FAIL(WinHttpSendRequest(r, NULL, 0, (void *)"ab", 2, 1, 0), ERROR_INVALID_PARAMETER);
    FAIL(WinHttpSendRequest(r, NULL, 0, (void *)"ab", 2, 2, 0), ERROR_WINHTTP_CANNOT_CONNECT);
    FAIL(WinHttpReceiveResponse(r, NULL), ERROR_WINHTTP_INCORRECT_HANDLE_STATE);
    FAIL(WinHttpQueryHeaders(r, WINHTTP_QUERY_STATUS_CODE, NULL, NULL, &bytes, NULL), ERROR_WINHTTP_INCORRECT_HANDLE_STATE);
    BYTE buf[4] = {42};
    FAIL(WinHttpReadData(r, buf, sizeof(buf), &bytes), ERROR_WINHTTP_INCORRECT_HANDLE_STATE);
    CHECK(bytes == 0 && buf[0] == 42);
    CHECK(WinHttpCloseHandle(r));
    FAIL(WinHttpCloseHandle(r), ERROR_INVALID_HANDLE);
    CHECK(WinHttpCloseHandle(c) && WinHttpCloseHandle(s));

    s = WinHttpOpen(NULL, WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, NULL, NULL, 0);
    c = WinHttpConnect(s, L"test.invalid", 0, 0);
    r = WinHttpOpenRequest(c, NULL, NULL, NULL, NULL, NULL, 0);
    CHECK(s && c && r);
    CHECK(WinHttpSetOption(r, WINHTTP_OPTION_UPGRADE_TO_WEB_SOCKET, NULL, 0));
    FAIL(WinHttpSendRequest(r, NULL, 0, NULL, 0, 0, 0), ERROR_WINHTTP_CANNOT_CONNECT);
    FAIL(WinHttpWebSocketCompleteUpgrade(r, 0), ERROR_WINHTTP_INCORRECT_HANDLE_STATE);
    SetLastError(42);
    WINHTTP_WEB_SOCKET_BUFFER_TYPE type;
    USHORT status;
    CHECK(WinHttpWebSocketReceive(r, buf, 4, &bytes, &type) == ERROR_WINHTTP_INCORRECT_HANDLE_TYPE);
    CHECK(WinHttpWebSocketQueryCloseStatus(NULL, &status, NULL, 0, &bytes) == ERROR_INVALID_HANDLE);
    CHECK(WinHttpWebSocketClose(NULL, 1000, NULL, 0) == ERROR_INVALID_HANDLE && GetLastError() == 42);
    CHECK(WinHttpCloseHandle(s));
    FAIL(WinHttpSendRequest(r, NULL, 0, NULL, 0, 0, 0), ERROR_INVALID_HANDLE);
    FAIL(WinHttpOpenRequest(c, NULL, NULL, NULL, NULL, NULL, 0), ERROR_INVALID_HANDLE);
    return 0x48545450;
}
