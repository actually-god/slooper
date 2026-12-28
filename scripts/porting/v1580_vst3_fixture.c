/* v1580 (card t_1627cb0a): v66's plug-in plus a record of its own teardown.
 * Built by scripts/porting/v66_build_fixtures.sh for both OSes.
 *
 * While alive an instance renders a constant 0.25, but only until the module
 * is exited: a host that runs ModuleExit/ExitDll while another instance is
 * live silences that one. Counters are module-global.
 */
#define _GNU_SOURCE /* pthread_getname_np */
#if defined(_WIN32)
#include <windows.h>
#else
#include <pthread.h>
#include <stdio.h>
#include <time.h>
#endif
#define GetPluginFactory v66_unused_factory
#define ModuleExit v66_unused_exit
#include "v66_vst3_fixture.c"
#undef GetPluginFactory
#undef ModuleExit

static volatile int32_t g_begun, g_done, g_exited, g_delay_ms;
static volatile uint64_t g_thread;

FX_API uint64_t FixtureThreadId(void) {
#if defined(_WIN32)
    return GetCurrentThreadId();
#else
    return (uint64_t)pthread_self();
#endif
}
FX_API int32_t FixtureTeardownsBegun(void) { return g_begun; }
FX_API int32_t FixtureTeardownsDone(void) { return g_done; }
FX_API uint64_t FixtureTeardownThread(void) { return g_thread; }
FX_API int32_t FixtureModuleExits(void) { return g_exited; }
FX_API void FixtureSetTeardownDelay(int32_t ms) { g_delay_ms = ms; }

static tresult slow_terminate(void* s) {
    (void)s;
    g_thread = FixtureThreadId();
    g_begun++;
#if defined(_WIN32)
    if (g_delay_ms > 0) Sleep((DWORD)g_delay_ms);
#else
    if (g_delay_ms > 0) {
        struct timespec ts = { g_delay_ms / 1000, (g_delay_ms % 1000) * 1000000L };
        nanosleep(&ts, NULL);
    }
    /* For checks against the real app, which cannot call the exports. */
    if (getenv("SLOOPER_FIXTURE_LOG")) {
        char name[16] = "";
        pthread_getname_np(pthread_self(), name, sizeof(name));
        fprintf(stderr, "FIXTURE teardown on thread '%s'\n", name);
    }
#endif
    g_done++;
    return kResultOk;
}

static tresult sounding_process(void* s, ProcessData* d) {
    tresult r = ap_process(s, d);
    for (int32_t b = 0; d && !g_exited && b < d->numOutputs; b++) {
        AudioBusBuffers* bus = (AudioBusBuffers*)d->outputs + b;
        float** ch = (float**)bus->channelBuffers;
        for (int32_t c = 0; ch && c < bus->numChannels; c++)
            for (int32_t i = 0; ch[c] && i < d->numSamples; i++) ch[c][i] = 0.25f;
    }
    return r;
}

static const void* comp_vt[14];
static const void* ap_vt[11];
static const void* factory_vt[7];
static Slot factory = { factory_vt, NULL };

static tresult create(void* s, const char* cid, const char* iid, void** out) {
    tresult result = fac_createInstance(s, cid, iid, out);
    if (result == kResultOk) {
        Fixture* f = FX(*out);
        f->comp.vt = comp_vt;
        f->ap.vt = ap_vt;
    }
    return result;
}

FX_API void* GetPluginFactory(void) {
    memcpy(comp_vt, VT_COMP, sizeof(comp_vt));
    comp_vt[4] = (void*)slow_terminate;
    memcpy(ap_vt, VT_AP, sizeof(ap_vt));
    ap_vt[9] = (void*)sounding_process;
    memcpy(factory_vt, VT_FAC, sizeof(factory_vt));
    factory_vt[6] = (void*)create;
    return &factory;
}

#if defined(_WIN32)
FX_API uint8_t InitDll(void) { return 1; }
FX_API uint8_t ExitDll(void) { g_exited++; return 1; }
#else
FX_API uint8_t ModuleExit(void) { g_exited++; return 1; }
#endif
