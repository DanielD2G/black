#define _WIN32_WINNT 0x0601
#include <windows.h>
#include <powrprof.h>
#include <stdint.h>
#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)

uint64_t entry(void) {
    SYSTEM_POWER_CAPABILITIES caps;
    CHECK(GetPwrCapabilities(&caps) && !caps.SystemBatteriesPresent && caps.SystemS5);
    CHECK(!GetPwrCapabilities(NULL) && GetLastError() == ERROR_NOACCESS);
    ULONG count = GetActiveProcessorCount(0);
    struct { ULONG Number, MaxMhz, CurrentMhz, MhzLimit, MaxIdleState, CurrentIdleState; } rows[65];
    CHECK(count && count <= 64);
    ULONG bytes = count * sizeof(rows[0]);
    rows[count].Number = rows[0].Number = 0xfeed;
    CHECK((ULONG)CallNtPowerInformation(ProcessorInformation, NULL, 0, rows, bytes-1) == 0xc0000023);
    CHECK(rows[0].Number == 0xfeed);
    CHECK(!CallNtPowerInformation(ProcessorInformation, NULL, 0, rows, bytes));
    for (ULONG i = 0; i < count; ++i)
        CHECK(rows[i].Number == i && rows[i].CurrentMhz && rows[i].MaxMhz >= rows[i].CurrentMhz);
    CHECK(rows[count].Number == 0xfeed);
    SYSTEM_BATTERY_STATE battery;
    CHECK(!CallNtPowerInformation(SystemBatteryState, NULL, 0, &battery, sizeof battery));
    CHECK(!battery.BatteryPresent && battery.AcOnLine);
    ULONG state = 0;
    CHECK(!CallNtPowerInformation(SystemExecutionState, NULL, 0, &state, sizeof state));
    CHECK(state & ES_USER_PRESENT);
    GUID *scheme = NULL;
    CHECK(PowerGetActiveScheme(NULL, &scheme) == ERROR_CALL_NOT_IMPLEMENTED && !scheme);
    return 0x50575231;
}
