/* v261_sc_vst3_fixture.c — a minimal VST3 plugin in raw COM C with a REAL
 * side-chain input bus (card t_4f016777, half 2: hosted-plugin SC buses).
 *
 * Purpose: give slooper's VST3 side-chain feed (v261) a deterministic
 * plugin to talk to in headless pins — the same role v66_vst3_fixture.c
 * plays for programs and v165 for MIDI. It exposes TWO audio input buses
 * the way real side-chain plugins do (lsp-plugins "Sidechain Compressor"
 * topology):
 *   bus 0  "In"   busType 0 (Main)      2ch  active by default
 *   bus 1  "SC"   busType 1 (SideChain) 2ch  INACTIVE by default —
 *                 a host that wants the key MUST call activateBus();
 *                 an inactive SC bus must keep the main path intact.
 * process() copies OUT = IN + 0.5 * SC per channel (so the key is audible
 * end-to-end) AND tallies raw observers into the state chunk (append-only
 * payload; pins parse their own layout):
 *   [i64 in_sum, i64 sc_sum, i64 blocks, i64 sc_blocks]
 * in_sum/sc_sum are per-bus |sample| sums (fixed-ish i64 via cast),
 * blocks counts process() calls, sc_blocks counts calls where a non-null
 * side-chain bus was presented — exactly the proof the pins demand:
 * activateBus + a fed SC bus makes sc_blocks>0 and sc_sum>0, and NO feed
 * keeps both zero.
 *
 * ABI source of truth: the `vst3` 0.3.0 Rust bindings vst3-host compiles
 * against (same layouts/vtable order/IID-per-platform scheme as
 * v66_vst3_fixture.c — this file copies those verified bytes verbatim).
 *
 * Build: scripts/porting/v261_build_fixtures.sh (host cc + llvm-mingw,
 * binaries COMMITTED under tests/fixtures/v261, CI never rebuilds).
 */
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#if defined(_WIN32)
#define FX_API __declspec(dllexport)
#else
#define FX_API __attribute__((visibility("default")))
#endif

typedef int32_t tresult;
#define kResultOk ((tresult)0)
#define kNoInterface ((tresult)-1)
#define kResultFalse ((tresult)-2)
#define kNotImplemented ((tresult)-3)

typedef uint32_t ParamID;
typedef double ParamValue;
typedef int32_t MediaType;
typedef int32_t BusDirection;
typedef int32_t BusType;
typedef uint64_t SpeakerArrangement;
typedef uint16_t TChar;
typedef uint8_t TBool;
#define kStringSize 128

/* IIDs per PLATFORM layout — verbatim from v66_vst3_fixture.c (bindings
 * support::uid() bytes; Windows = classic GUID, POSIX = per-32-bit-group
 * big-endian. Do NOT "normalize": the host memcmps these exactly. */
#if defined(_WIN32)
static const uint8_t IID_FUNKNOWN[16]          = {0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0xC0,0x00,0x00,0x00,0x00,0x00,0x00,0x46};
static const uint8_t IID_IPLUGINBASE[16]       = {0xDB,0x8D,0x88,0x22,0x6E,0x15,0xAE,0x45,0x83,0x58,0xB3,0x48,0x08,0x19,0x06,0x25};
static const uint8_t IID_ICOMPONENT[16]        = {0x31,0xFF,0x31,0xE8,0xD5,0xF2,0x01,0x43,0x92,0x8E,0xBB,0xEE,0x25,0x69,0x78,0x02};
static const uint8_t IID_IAUDIOPROCESSOR[16]   = {0x99,0x3F,0x04,0x42,0xDA,0xB7,0x3C,0x45,0xA5,0x69,0xE7,0x9D,0x9A,0xAE,0xC3,0x3D};
static const uint8_t IID_IEDITCONTROLLER[16]   = {0xE3,0xBB,0xD7,0xDC,0x42,0x77,0x8D,0x44,0xA8,0x74,0xAA,0xCC,0x97,0x9C,0x75,0x9E};
static const uint8_t IID_IPLUGINFACTORY[16]    = {0x1C,0x81,0x4D,0x7A,0x11,0x52,0x1F,0x4A,0xAE,0xD9,0xD2,0xEE,0x0B,0x43,0xBF,0x9F};
#else
static const uint8_t IID_FUNKNOWN[16]          = {0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00,0xC0,0x00,0x00,0x00,0x00,0x00,0x00,0x46};
static const uint8_t IID_IPLUGINBASE[16]       = {0x22,0x88,0x8D,0xDB,0x15,0x6E,0x45,0xAE,0x83,0x58,0xB3,0x48,0x08,0x19,0x06,0x25};
static const uint8_t IID_ICOMPONENT[16]        = {0xE8,0x31,0xFF,0x31,0xF2,0xD5,0x43,0x01,0x92,0x8E,0xBB,0xEE,0x25,0x69,0x78,0x02};
static const uint8_t IID_IAUDIOPROCESSOR[16]   = {0x42,0x04,0x3F,0x99,0xB7,0xDA,0x45,0x3C,0xA5,0x69,0xE7,0x9D,0x9A,0xAE,0xC3,0x3D};
static const uint8_t IID_IEDITCONTROLLER[16]   = {0xDC,0xD7,0xBB,0xE3,0x77,0x42,0x44,0x8D,0xA8,0x74,0xAA,0xCC,0x97,0x9C,0x75,0x9E};
static const uint8_t IID_IPLUGINFACTORY[16]    = {0x7A,0x4D,0x81,0x1C,0x52,0x11,0x4A,0x1F,0xAE,0xD9,0xD2,0xEE,0x0B,0x43,0xBF,0x9F};
#endif

#define kCanAutomate 1
#define kDefaultActive 1

typedef char char8;
typedef struct { int32_t mediaType; int32_t direction; int32_t channelCount; TChar name[kStringSize];
                 int32_t busType; uint32_t flags; } BusInfo;
typedef struct { int32_t processMode; int32_t symbolicSampleSize; int32_t numSamples; int32_t numInputs;
                 int32_t numOutputs; void* inputs; void* outputs; void* inputParameterChanges;
                 void* outputParameterChanges; void* inputEvents; void* outputEvents; void* processContext; } ProcessData;
typedef struct { int32_t processMode; int32_t symbolicSampleSize; int32_t maxSamplesPerBlock; double sampleRate; } ProcessSetup;
typedef struct { int32_t numChannels; uint64_t silenceFlags; void* channelBuffers; } AudioBusBuffers;
typedef struct { ParamID id; TChar title[kStringSize]; TChar shortTitle[kStringSize]; TChar units[kStringSize];
                 int32_t stepCount; ParamValue defaultNormalizedValue; int32_t unitId; int32_t flags; } ParameterInfo;
typedef struct { uint8_t cid[16]; int32_t cardinality; char8 category[32]; char8 name[64]; } PClassInfo;
typedef struct { char8 vendor[64]; char8 url[256]; char8 email[128]; int32_t flags; } PFactoryInfo;

static const uint8_t CLASS_UID[16] = {'V','2','6','1','s','c','F','x','0','1','2','3','4','5','6','7'};

typedef struct Fixture Fixture;
typedef struct { const void** vt; Fixture* self; } Slot;

struct Fixture {
    int refs;
    double sample_rate;
    /* activateBus bookkeeping: pins prove the host OPTED INTO the SC bus. */
    int sc_active;         /* bus 1 activation state (VST3 default: off)  */
    /* raw observers -> state chunk (see header for the layout). */
    int64_t in_sum, sc_sum;
    int64_t blocks, sc_blocks;
    Slot comp; Slot ap; Slot ec;
};

#define FX(self0) (((Slot*)(self0))->self)

static void put_name(TChar out[kStringSize], const char* ascii) {
    int i = 0;
    for (; ascii[i]; i++) out[i] = (TChar)(unsigned char)ascii[i];
    out[i] = 0;
}

static tresult unk_qi(void* self0, const uint8_t iid[16], void** obj);
static uint32_t unk_addref(void* self0);
static uint32_t unk_release(void* self0);

/* ---- IComponent (+ IPluginBase prefix) ---- */
static tresult c_initialize(void* s, void* ctx) { (void)s; (void)ctx; return kResultOk; }
static tresult c_terminate(void* s) { (void)s; return kResultOk; }
static tresult c_getControllerClassId(void* s, uint8_t* cid) { (void)s; (void)cid; return kNotImplemented; }
static tresult c_setIoMode(void* s, int32_t m) { (void)s; (void)m; return kNotImplemented; }
static int32_t c_getBusCount(void* s, MediaType media, BusDirection dir) {
    (void)s;
    if (media == 0) return dir == 0 ? 2 : 1;   /* inputs: Main + SideChain; 1 out */
    if (media == 1) return dir == 0 ? 1 : 0;   /* event in (host passes none)     */
    return 0;
}
static tresult c_getBusInfo(void* s, MediaType media, BusDirection dir, int32_t index, BusInfo* bus) {
    (void)s;
    if (!bus) return kResultFalse;
    if (media != 0 && media != 1) return kResultFalse;
    if (media == 1) {
        if (index != 0 || dir != 0) return kResultFalse;
        memset(bus, 0, sizeof(*bus));
        bus->mediaType = 1; bus->direction = 0; bus->channelCount = 1;
        bus->busType = 0; bus->flags = kDefaultActive;
        put_name(bus->name, "Events");
        return kResultOk;
    }
    if (dir == 1 && index != 0) return kResultFalse;
    if (dir == 0 && (index < 0 || index > 1)) return kResultFalse;
    memset(bus, 0, sizeof(*bus));
    bus->mediaType = 0;
    bus->direction = dir;
    bus->channelCount = 2;
    if (dir == 1) { bus->busType = 0; bus->flags = kDefaultActive; put_name(bus->name, "Out"); }
    else if (index == 0) { bus->busType = 0; bus->flags = kDefaultActive; put_name(bus->name, "In"); }
    else { bus->busType = 1 /* kSideChain */; bus->flags = 0 /* NOT active: host opts in */;
           put_name(bus->name, "SC"); }
    return kResultOk;
}
static tresult c_getRoutingInfo(void* s, void* a, void* b) { (void)s; (void)a; (void)b; return kNotImplemented; }
static tresult c_activateBus(void* s, MediaType media, BusDirection dir, int32_t index, TBool state) {
    Fixture* f = FX(s);
    if (media == 0 && dir == 0 && index == 1) f->sc_active = state ? 1 : 0;
    return kResultOk;
}
static tresult c_setActive(void* s, TBool state) { (void)s; (void)state; return kResultOk; }
static tresult c_setState(void* s, void* stream);
static tresult c_getState(void* s, void* stream);

/* ---- IAudioProcessor ---- */
static tresult ap_setBusArrangements(void* s, SpeakerArrangement* ins, int32_t nIn, SpeakerArrangement* outs, int32_t nOut) {
    (void)s; (void)ins; (void)nIn; (void)outs; (void)nOut; return kResultOk;
}
static tresult ap_getBusArrangement(void* s, BusDirection dir, int32_t index, SpeakerArrangement* arr) {
    (void)s; (void)dir; (void)index;
    if (arr) *arr = 3; /* kStereo on every bus this fixture declares */
    return kResultOk;
}
static tresult ap_canProcessSampleSize(void* s, int32_t size) { (void)s; return size == 0 ? kResultOk : kResultFalse; }
static uint32_t ap_getLatencySamples(void* s) { (void)s; return 0; }
static tresult ap_setupProcessing(void* s, ProcessSetup* setup) {
    Fixture* f = FX(s);
    if (setup) f->sample_rate = setup->sampleRate;
    return kResultOk;
}
static tresult ap_setProcessing(void* s, TBool state) { (void)s; (void)state; return kResultOk; }

/* |x| accumulation over one bus, skipping null channel arrays (inactive
 * buses legally carry null sample addresses — VST3 host contract). */
static int64_t bus_energy(AudioBusBuffers* bus, int32_t frames) {
    float** ch = (float**)bus->channelBuffers;
    int64_t sum = 0;
    if (!ch) return 0;
    for (int32_t c = 0; c < bus->numChannels; c++) {
        float* d = ch[c];
        if (!d) continue;
        for (int32_t i = 0; i < frames; i++) sum += (int64_t)((d[i] < 0 ? -d[i] : d[i]) * 1000000.0);
    }
    return sum;
}

static tresult ap_process(void* s, ProcessData* d) {
    Fixture* f = FX(s);
    if (!d) return kResultOk;
    f->blocks++;
    AudioBusBuffers* ins = (AudioBusBuffers*)d->inputs;
    AudioBusBuffers* outs = (AudioBusBuffers*)d->outputs;
    AudioBusBuffers* mainb = NULL;
    AudioBusBuffers* scb = NULL;
    /* Bus order = input bus index order (the crate supplies every bus,
     * active or not). Bus 0 main, bus 1 side-chain. */
    if (ins && d->numInputs >= 1) mainb = &ins[0];
    if (ins && d->numInputs >= 2) scb = &ins[1];
    if (mainb) f->in_sum += bus_energy(mainb, d->numSamples);
    if (scb) {
        int64_t e = bus_energy(scb, d->numSamples);
        if (e > 0) f->sc_blocks++;
        f->sc_sum += e;
    }
    /* OUT = IN + 0.5 * SC per channel (input-plus-key echo: probe-safe). */
    for (int32_t b = 0; b < d->numOutputs; b++) {
        AudioBusBuffers* ob = &outs[b];
        float** oc = (float**)ob->channelBuffers;
        if (!oc) continue;
        for (int32_t c = 0; c < ob->numChannels; c++) {
            float* o = oc[c];
            if (!o) continue;
            float** mch = mainb ? (float**)mainb->channelBuffers : NULL;
            float** cch = scb ? (float**)scb->channelBuffers : NULL;
            const float* m = (mch && c < mainb->numChannels) ? mch[c] : NULL;
            const float* k = (cch && c < scb->numChannels) ? cch[c] : NULL;
            for (int32_t i = 0; i < d->numSamples; i++)
                o[i] = (m ? m[i] : 0.0f) + 0.5f * (k ? k[i] : 0.0f);
        }
    }
    return kResultOk;
}
static uint32_t ap_getTailSamples(void* s) { (void)s; return 0; }

/* ---- IEditController (minimal: one param keeps the mirror non-empty) ---- */
static tresult ec_setComponentState(void* s, void* st) { (void)s; (void)st; return kNotImplemented; }
static int32_t ec_getParameterCount(void* s) { (void)s; return 1; }
static tresult ec_getParameterInfo(void* s, int32_t index, ParameterInfo* info) {
    (void)s;
    if (!info || index != 0) return kResultFalse;
    memset(info, 0, sizeof(*info));
    info->id = 100;
    put_name(info->title, "mode"); put_name(info->shortTitle, "mode"); put_name(info->units, "");
    info->defaultNormalizedValue = 0.5;
    info->flags = kCanAutomate;
    return kResultOk;
}
static tresult ec_getParamStringByValue(void* s, ParamID id, ParamValue v, TChar out[kStringSize]) { (void)s; (void)id; (void)v; (void)out; return kNotImplemented; }
static tresult ec_getParamValueByString(void* s, ParamID id, TChar* str, ParamValue* v) { (void)s; (void)id; (void)str; (void)v; return kNotImplemented; }
static ParamValue ec_normalizedParamToPlain(void* s, ParamID id, ParamValue v) { (void)s; (void)id; return v; }
static ParamValue ec_plainParamToNormalized(void* s, ParamID id, ParamValue v) { (void)s; (void)id; return v; }
static ParamValue ec_getParamNormalized(void* s, ParamID id) { (void)s; (void)id; return 0.5; }
static tresult ec_setParamNormalized(void* s, ParamID id, ParamValue v) { (void)s; (void)id; (void)v; return kResultOk; }
static tresult ec_setComponentHandler(void* s, void* h) { (void)s; (void)h; return kResultOk; }
static void* ec_createView(void* s, const char* name) { (void)s; (void)name; return 0; }

/* ---- FUnknown ---- */
static tresult unk_qi(void* self0, const uint8_t iid[16], void** obj) {
    Slot* slot = (Slot*)self0;
    Fixture* f = slot->self;
    if (!obj) return kResultFalse;
    *obj = 0;
    if (!memcmp(iid, IID_FUNKNOWN, 16) || !memcmp(iid, IID_IPLUGINBASE, 16) || !memcmp(iid, IID_ICOMPONENT, 16)) *obj = &f->comp;
    else if (!memcmp(iid, IID_IAUDIOPROCESSOR, 16)) *obj = &f->ap;
    else if (!memcmp(iid, IID_IEDITCONTROLLER, 16)) *obj = &f->ec;
    else return kNoInterface;
    f->refs++;
    return kResultOk;
}
static uint32_t unk_addref(void* self0) { return (uint32_t)(++FX(self0)->refs); }
static uint32_t unk_release(void* self0) {
    Fixture* f = FX(self0);
    int r = --f->refs;
    if (r == 0) free(f);
    return (uint32_t)r;
}

/* ---- state streams ---- */
static tresult stream_write(void* st, const void* buf, uint64_t size, uint64_t* written) {
    void** vt = *(void***)st;
    return ((tresult (*)(void*, const void*, uint64_t, uint64_t*))vt[4])(st, buf, size, written);
}
static tresult stream_read(void* st, void* buf, uint64_t size, uint64_t* got) {
    void** vt = *(void***)st;
    return ((tresult (*)(void*, void*, uint64_t, uint64_t*))vt[3])(st, buf, size, got);
}
static tresult c_setState(void* s, void* stream) {
    Fixture* f = FX(s);
    if (!stream) return kResultFalse;
    int64_t obs[4] = {0, 0, 0, 0}; uint64_t got = 0;
    if (stream_read(stream, obs, (int64_t)sizeof(obs), &got) != kResultOk) return kResultFalse;
    f->in_sum = obs[0]; f->sc_sum = obs[1]; f->blocks = obs[2]; f->sc_blocks = obs[3];
    return kResultOk;
}
static tresult c_getState(void* s, void* stream) {
    Fixture* f = FX(s);
    if (!stream) return kResultFalse;
    int64_t obs[4] = { f->in_sum, f->sc_sum, f->blocks, f->sc_blocks };
    uint64_t written = 0;
    if (stream_write(stream, obs, (int64_t)sizeof(obs), &written) != kResultOk) return kResultFalse;
    return kResultOk;
}

/* ---- vtables (slot order MUST equal the bindings / official headers) ---- */
static const void* VT_COMP[14] = {
    (void*)unk_qi, (void*)unk_addref, (void*)unk_release,
    (void*)c_initialize, (void*)c_terminate,
    (void*)c_getControllerClassId, (void*)c_setIoMode, (void*)c_getBusCount, (void*)c_getBusInfo,
    (void*)c_getRoutingInfo, (void*)c_activateBus, (void*)c_setActive, (void*)c_setState, (void*)c_getState,
};
static const void* VT_AP[11] = {
    (void*)unk_qi, (void*)unk_addref, (void*)unk_release,
    (void*)ap_setBusArrangements, (void*)ap_getBusArrangement, (void*)ap_canProcessSampleSize,
    (void*)ap_getLatencySamples, (void*)ap_setupProcessing, (void*)ap_setProcessing,
    (void*)ap_process, (void*)ap_getTailSamples,
};
static const void* VT_EC[18] = {
    (void*)unk_qi, (void*)unk_addref, (void*)unk_release,
    (void*)c_initialize, (void*)c_terminate,
    (void*)ec_setComponentState, (void*)c_setState, (void*)c_getState,
    (void*)ec_getParameterCount, (void*)ec_getParameterInfo, (void*)ec_getParamStringByValue,
    (void*)ec_getParamValueByString, (void*)ec_normalizedParamToPlain, (void*)ec_plainParamToNormalized,
    (void*)ec_getParamNormalized, (void*)ec_setParamNormalized, (void*)ec_setComponentHandler,
    (void*)ec_createView,
};

/* ---- factory ---- */
static tresult fac_qi(void* s, const uint8_t iid[16], void** obj) {
    (void)s;
    if (!obj) return kResultFalse;
    *obj = 0;
    if (!memcmp(iid, IID_FUNKNOWN, 16) || !memcmp(iid, IID_IPLUGINFACTORY, 16)) { *obj = (void*)s; return kResultOk; }
    return kNoInterface;
}
static uint32_t fac_addref(void* s) { (void)s; return 2; }
static uint32_t fac_release(void* s) { (void)s; return 1; }
static tresult fac_getFactoryInfo(void* s, PFactoryInfo* info) {
    (void)s;
    if (!info) return kResultFalse;
    memset(info, 0, sizeof(*info));
    memcpy(info->vendor, "Slooper Fixture", 15);
    memcpy(info->url, "https://github.com/actually-god/slooper", 39);
    memcpy(info->email, "dev@example.invalid", 19);
    return kResultOk;
}
static int32_t fac_countClasses(void* s) { (void)s; return 1; }
static tresult fac_getClassInfo(void* s, int32_t index, PClassInfo* info) {
    (void)s;
    if (!info || index != 0) return kResultFalse;
    memset(info, 0, sizeof(*info));
    memcpy(info->cid, CLASS_UID, 16);
    info->cardinality = 2147483647; /* kManyInstances */
    memcpy(info->category, "Audio Module Class", 18);
    memcpy(info->name, "V261 SC", 7);
    return kResultOk;
}
static tresult fac_createInstance(void* s, const char* cid, const char* iid, void** obj) {
    (void)s;
    if (!obj) return kResultFalse;
    *obj = 0;
    if (memcmp(cid, CLASS_UID, 16) != 0) return kResultFalse;
    Fixture* f = (Fixture*)calloc(1, sizeof(Fixture));
    if (!f) return kResultFalse;
    f->refs = 1; f->sample_rate = 44100.0;
    f->comp.vt = VT_COMP; f->comp.self = f;
    f->ap.vt = VT_AP; f->ap.self = f;
    f->ec.vt = VT_EC; f->ec.self = f;
    *obj = &f->comp;
    (void)iid;
    return kResultOk;
}
static const void* VT_FAC[7] = {
    (void*)fac_qi, (void*)fac_addref, (void*)fac_release,
    (void*)fac_getFactoryInfo, (void*)fac_countClasses, (void*)fac_getClassInfo, (void*)fac_createInstance,
};
static Slot g_factory = { VT_FAC, 0 };

FX_API int ModuleEntry(void* handle) { (void)handle; return 1; }
FX_API void ModuleExit(void) {}
FX_API void* GetPluginFactory(void) { return (void*)&g_factory; }
