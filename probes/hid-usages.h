#pragma once
#include <hidsdi.h>

static int check_hid_usages(void) {
    RAWINPUTDEVICELIST devices[4];
    UINT count = 4;
    UINT found = GetRawInputDeviceList(devices, &count, sizeof(*devices));
    if (!found || found > 4 || devices[0].dwType != RIM_TYPEHID)
        return 0;
    ULONG_PTR storage[8];
    UINT size = 0;
    if (GetRawInputDeviceInfoW(devices[0].hDevice, RIDI_PREPARSEDDATA, NULL, &size) != 0 ||
        !size || size > sizeof(storage))
        return 0;
    UINT read = GetRawInputDeviceInfoW(devices[0].hDevice, RIDI_PREPARSEDDATA, storage, &size);
    if (read != size)
        return 0;
    PHIDP_PREPARSED_DATA d = (void *)storage;
    HIDP_CAPS caps;
    char report[13];
    if (HidP_GetCaps(d, &caps) != HIDP_STATUS_SUCCESS || caps.InputReportByteLength != sizeof(report) ||
        HidP_MaxUsageListLength(HidP_Input, 9, d) != 14 ||
        HidP_InitializeReportForID(HidP_Input, 1, d, report, 13) != HIDP_STATUS_REPORT_DOES_NOT_EXIST ||
        HidP_InitializeReportForID(HidP_Input, 0, d, report, 13) != HIDP_STATUS_SUCCESS)
        return 0;
    USAGE buttons[] = {14, 1, 6};
    ULONG n = 3;
    if (HidP_SetUsages(HidP_Input, 9, 0, buttons, &n, d, report, 13) != HIDP_STATUS_SUCCESS ||
        HidP_SetUsageValue(HidP_Input, 1, 0, 0x30, 0xa345, d, report, 13) != HIDP_STATUS_SUCCESS ||
        HidP_SetUsageValue(HidP_Input, 1, 0, 0x35, 0xf3, d, report, 13) != HIDP_STATUS_SUCCESS ||
        HidP_SetUsageValue(HidP_Input, 1, 0, 0x34, 0xffff, d, report, 12) != HIDP_STATUS_INVALID_REPORT_LENGTH)
        return 0;
    USAGE_AND_PAGE pairs[3];
    if (HidP_GetUsagesEx(HidP_Input, 0, pairs, &n, d, report, 13) != HIDP_STATUS_SUCCESS ||
        n != 3 || pairs[1].Usage != 6 || pairs[1].UsagePage != 9)
        return 0;
    n = 1;
    if (HidP_UnsetUsages(HidP_Input, 9, 0, buttons, &n, d, report, 13) != HIDP_STATUS_SUCCESS ||
        HidP_UnsetUsages(HidP_Input, 9, 0, buttons, &n, d, report, 13) != HIDP_STATUS_BUTTON_NOT_PRESSED ||
        HidP_GetUsages(HidP_Input, 9, 0, buttons, &n, d, report, 13) != HIDP_STATUS_BUFFER_TOO_SMALL ||
        n != 2 || buttons[0] != 1 || buttons[1] != 1 ||
        HidP_GetUsages(HidP_Input, 9, 0, buttons, &n, d, report, 13) != HIDP_STATUS_SUCCESS ||
        n != 2 || buttons[1] != 6)
        return 0;
    ULONG x = 0, rt = 0;
    return HidP_GetUsageValue(HidP_Input, 1, 0, 0x30, &x, d, report, 13) == HIDP_STATUS_SUCCESS &&
           HidP_GetUsageValue(HidP_Input, 1, 0, 0x35, &rt, d, report, 13) == HIDP_STATUS_SUCCESS &&
           x == 0xa345 && rt == 0xf3 && report[1] == 0x21 && !report[2] && !report[10] && !report[11];
}
