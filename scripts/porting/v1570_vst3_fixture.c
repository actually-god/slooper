/* v1570: a VST3 suite, three plugins in one bundle, listed after the kind of
 * controller class real bundles also export. Built by v66_build_fixtures.sh.
 * v66's plumbing, except that each plugin renders its own constant level, so
 * a pin can hear WHICH plugin was opened. Counters tell how many components
 * and editor views each plugin was asked for.
 */
#define GetPluginFactory v66_unused_factory
#include "v66_vst3_fixture.c"
#undef GetPluginFactory

#if defined(_WIN32)
static const uint8_t IID_IPLUGINFACTORY2[16] = {0x50,0xB6,0x07,0x00,0x4B,0xF2,0x0B,0x4C,0xA4,0x64,0xED,0xB9,0xF0,0x0B,0x2A,0xBB};
#else
static const uint8_t IID_IPLUGINFACTORY2[16] = {0x00,0x07,0xB6,0x50,0xF2,0x4B,0x4C,0x0B,0xA4,0x64,0xED,0xB9,0xF0,0x0B,0x2A,0xBB};
#endif

typedef struct { uint8_t cid[16]; int32_t cardinality; char8 category[32]; char8 name[64]; uint32_t classFlags;
                 char8 subCategories[128]; char8 vendor[64]; char8 version[64]; char8 sdkVersion[64]; } PClassInfo2;

#define N_PLUGINS 3
static const char* kNames[N_PLUGINS] = {"Suite Quiet", "Suite Loud", "Suite Synth"};
static const char* kKinds[N_PLUGINS] = {"Fx|Tools", "Fx|Dynamics", "Instrument|Synth"};
static const float kLevels[N_PLUGINS] = {0.125f, 0.5f, 0.25f};
static int32_t g_creates[N_PLUGINS];
static int32_t g_views[N_PLUGINS];
FX_API int32_t FixtureCreateCount(int32_t i) { return g_creates[i]; }
FX_API int32_t FixtureViewCount(int32_t i) { return g_views[i]; }

static void suite_cid(int i, uint8_t out[16]) {
    memcpy(out, "V1570suite-plug-", 16);
    out[15] = (uint8_t)('A' + i);
}

/* The host only releases this view: loading asks "do you have an editor?". */
static tresult view_qi(void* s, const uint8_t iid[16], void** obj) { (void)s; (void)iid; if (obj) *obj = 0; return kNoInterface; }
static uint32_t view_ref(void* s) { (void)s; return 1; }
static const void* VT_VIEW[3] = { (void*)view_qi, (void*)view_ref, (void*)view_ref };
static Slot g_view = { VT_VIEW, 0 };

static const void* ap_vt[N_PLUGINS][11];
static const void* ec_vt[N_PLUGINS][18];

static tresult suite_process(void* s, ProcessData* d, int i) {
    tresult r = ap_process(s, d);
    for (int32_t b = 0; d && b < d->numOutputs; b++) {
        AudioBusBuffers* bus = (AudioBusBuffers*)d->outputs + b;
        float** ch = (float**)bus->channelBuffers;
        for (int32_t c = 0; c < bus->numChannels; c++)
            for (int32_t k = 0; ch && ch[c] && k < d->numSamples; k++) ch[c][k] = kLevels[i];
    }
    return r;
}
static tresult process_0(void* s, ProcessData* d) { return suite_process(s, d, 0); }
static tresult process_1(void* s, ProcessData* d) { return suite_process(s, d, 1); }
static tresult process_2(void* s, ProcessData* d) { return suite_process(s, d, 2); }
static void* view_0(void* s, const char* n) { (void)s; (void)n; g_views[0]++; return &g_view; }
static void* view_1(void* s, const char* n) { (void)s; (void)n; g_views[1]++; return &g_view; }
static void* view_2(void* s, const char* n) { (void)s; (void)n; g_views[2]++; return &g_view; }

/* Class 0 is a controller; the plugins follow. */
static int32_t suite_count(void* s) { (void)s; return N_PLUGINS + 1; }
static tresult suite_info(void* s, int32_t index, PClassInfo* info) {
    (void)s;
    if (!info || index < 0 || index > N_PLUGINS) return kResultFalse;
    memset(info, 0, sizeof(*info));
    info->cardinality = 2147483647;
    if (index == 0) {
        memcpy(info->cid, "V1570controller!", 16);
        strcpy(info->category, "Component Controller Class");
        strcpy(info->name, "Suite Controller");
        return kResultOk;
    }
    suite_cid(index - 1, info->cid);
    strcpy(info->category, "Audio Module Class");
    strcpy(info->name, kNames[index - 1]);
    return kResultOk;
}
static tresult suite_info2(void* s, int32_t index, PClassInfo2* info) {
    PClassInfo base;
    if (!info || suite_info(s, index, &base) != kResultOk) return kResultFalse;
    memset(info, 0, sizeof(*info));
    memcpy(info, &base, sizeof(base));
    if (index > 0) strcpy(info->subCategories, kKinds[index - 1]);
    return kResultOk;
}
static tresult suite_create(void* s, const char* cid, const char* iid, void** out) {
    for (int i = 0; i < N_PLUGINS; i++) {
        uint8_t want[16];
        suite_cid(i, want);
        if (memcmp(cid, want, 16)) continue;
        tresult r = fac_createInstance(s, (const char*)CLASS_UID, iid, out);
        if (r == kResultOk) {
            FX(*out)->ap.vt = ap_vt[i];
            FX(*out)->ec.vt = ec_vt[i];
            g_creates[i]++;
        }
        return r;
    }
    if (out) *out = 0;
    return kResultFalse;
}
static tresult suite_qi(void* s, const uint8_t iid[16], void** obj) {
    if (obj && !memcmp(iid, IID_IPLUGINFACTORY2, 16)) { *obj = s; return kResultOk; }
    return fac_qi(s, iid, obj);
}
static const void* VT_SUITE[8] = {
    (void*)suite_qi, (void*)fac_addref, (void*)fac_release, (void*)fac_getFactoryInfo,
    (void*)suite_count, (void*)suite_info, (void*)suite_create, (void*)suite_info2,
};
static Slot g_suite = { VT_SUITE, 0 };

FX_API void* GetPluginFactory(void) {
    void* process[N_PLUGINS] = { (void*)process_0, (void*)process_1, (void*)process_2 };
    void* view[N_PLUGINS] = { (void*)view_0, (void*)view_1, (void*)view_2 };
    for (int i = 0; i < N_PLUGINS; i++) {
        memcpy(ap_vt[i], VT_AP, sizeof(VT_AP));
        ap_vt[i][9] = process[i];
        memcpy(ec_vt[i], VT_EC, sizeof(VT_EC));
        ec_vt[i][17] = view[i];
    }
    return &g_suite;
}
