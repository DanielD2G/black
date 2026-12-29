// What the device announces: every format, the structures of CheckFeatureSupport, and whether a device of a level is there.
// tools/matrix12/judge.py says what each answer has to have.

static void caps_make(Cell *c) {
    static const UINT levels[] = {D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_12_0, D3D_FEATURE_LEVEL_12_1,
                                  D3D_FEATURE_LEVEL_12_2};
    char text[256];
    HRESULT hr;
    if (c->level) {
        sprintf(text, "0x%x", (UINT)D3D12CreateDevice(NULL, c->level, &IID_ID3D12Device, NULL));
    } else if (c->bytes) {                          // A structure begins with what it wants to know.
        union { UINT words[32]; D3D12_FEATURE_DATA_FEATURE_LEVELS levels; } data = {{c->word}};
        const int list = c->feature == D3D12_FEATURE_FEATURE_LEVELS;
        if (c->bytes > sizeof(data))
            give_up("a structure without room in", c->key, c->bytes);
        if (list)
            data.levels.NumFeatureLevels = COUNT(levels), data.levels.pFeatureLevelsRequested = levels;
        hr = ID3D12Device_CheckFeatureSupport(device, c->feature, &data, c->bytes);
        if (list)
            data.levels.pFeatureLevelsRequested = NULL;     // An address is another one in every run.
        char *s = text + sprintf(text, FAILED(hr) ? "hr=0x%x" : "", (UINT)hr);
        for (UINT i = 0; SUCCEEDED(hr) && i < c->bytes / 4; ++i)
            s += sprintf(s, i ? " 0x%x" : "0x%x", data.words[i]);
    } else {
        D3D12_FEATURE_DATA_FORMAT_SUPPORT support = {.Format = c->res};
        D3D12_FEATURE_DATA_FORMAT_INFO info = {.Format = c->res};
        UINT quality[3];
        for (UINT i = 0; i < COUNT(quality); ++i) {
            D3D12_FEATURE_DATA_MULTISAMPLE_QUALITY_LEVELS q = {.Format = c->res, .SampleCount = 2u << i};
            hr = ID3D12Device_CheckFeatureSupport(device, D3D12_FEATURE_MULTISAMPLE_QUALITY_LEVELS, &q, sizeof(q));
            quality[i] = SUCCEEDED(hr) ? q.NumQualityLevels : 0;
        }
        if (FAILED(ID3D12Device_CheckFeatureSupport(device, D3D12_FEATURE_FORMAT_INFO, &info, sizeof(info))))
            info.PlaneCount = 0;
        hr = ID3D12Device_CheckFeatureSupport(device, D3D12_FEATURE_FORMAT_SUPPORT, &support, sizeof(support));
        if (FAILED(hr))
            sprintf(text, "hr=0x%x", (UINT)hr);
        else
            sprintf(text, "0x%x 0x%x %u,%u,%u %u", (UINT)support.Support1, (UINT)support.Support2, quality[0], quality[1], quality[2],
                    (UINT)info.PlaneCount);
    }
    raw_answer(c, W_raw, text);
}

static const Work caps_works[] = {{.make = caps_make}};
GROUP(caps);
#undef LAST_GROUP
#define LAST_GROUP &group_caps
