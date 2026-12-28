/* Build the Linux editor regression fixture from the repo root:
 * cc -O2 -fPIC -shared -o tests/fixtures/v970/refuse-vst3.so \
 *   scripts/porting/v970_vst3_fixture.c -lX11
 * Reuse v66's audio/controller plumbing; replace the component state
 * methods and supply a real XEmbed child. The bank is not a parameter.
 *
 * v1590 variant (a patch change the plugin never reports to the host):
 * cc -O2 -fPIC -shared -DSLOOPER_FIXTURE_SILENT \
 *   -o tests/fixtures/v1590/silent-vst3.so \
 *   scripts/porting/v970_vst3_fixture.c -lX11
 */
#define GetPluginFactory v66_unused_factory
#include "v66_vst3_fixture.c"
#undef GetPluginFactory
#include <X11/Xlib.h>

/* The first restore of bank 42 succeeds (sounding instance). A second
 * restore of that bank refuses (shadow). Bank 0 is the factory default
 * and can be restored, making a destructive shadow rebuild observable.
 */
static tresult bank_set(void* s, void* stream) {
    static int restored_42;
    int32_t bank;
    int32_t got = 0;
    void** vt = *(void***)stream;
    if (((tresult (*)(void*, void*, int32_t, int32_t*))vt[3])(stream, &bank, 4, &got) != kResultOk || got != 4)
        return 1; /* Steinberg kResultFalse */
    if (bank == 42 && restored_42++) return 1;
    FX(s)->mo_rpn_active = bank; /* reuse an observer slot, no MIDI in this rig */
#ifdef SLOOPER_FIXTURE_SILENT
    FX(s)->mo_rpn_msb = 0; /* reloaded from a saved chunk */
#endif
    return kResultOk;
}

#ifdef SLOOPER_FIXTURE_SILENT
/* FixtureSilentBank changes the bank of every instance without telling the
 * host, like a cable drawn in Cardinal. A negative bank makes getState
 * refuse. FixtureStateReads counts getState calls. */
#include <stdatomic.h>
static _Atomic int32_t g_bank, g_reads;
FX_API void FixtureSilentBank(int32_t bank) { g_bank = bank; }
FX_API int32_t FixtureStateReads(void) { return g_reads; }
#endif

static tresult bank_get(void* s, void* stream) {
    int32_t bank = FX(s)->mo_rpn_active;
#ifdef SLOOPER_FIXTURE_SILENT
    g_reads++;
    /* Only the windows see the silent edit. A new instance loaded for the
     * readback check must have received its bank through bank_set. */
    if (FX(s)->mo_rpn_msb) bank = g_bank;
    if (bank < 0) return 1;
#endif
    int32_t written = 0;
    void** vt = *(void***)stream;
    return ((tresult (*)(void*, const void*, int32_t, int32_t*))vt[4])(stream, &bank, 4, &written);
}

typedef struct {
    const void** vt;
    uint32_t refs;
    Display* display;
} View;

static uint32_t view_addref(View* v) { return ++v->refs; }
static uint32_t view_release(View* v) {
    uint32_t refs = --v->refs;
    if (!refs) free(v);
    return refs;
}
static tresult view_qi(View* v, const uint8_t iid[16], void** out) {
    static const uint8_t plug_view[16] = {0x5b,0xc3,0x25,0x07,0xd0,0x60,0x49,0xea,0xa6,0x15,0x1b,0x52,0x2b,0x75,0x5b,0x29};
    *out = NULL;
    if (memcmp(iid, IID_FUNKNOWN, 16) && memcmp(iid, plug_view, 16)) return kNoInterface;
    *out = v;
    view_addref(v);
    return kResultOk;
}
static tresult view_platform(View* v, const char* platform) {
    (void)v;
    return strcmp(platform, "X11EmbedWindowID") ? 1 : kResultOk;
}
static tresult view_attach(View* v, void* parent, const char* platform) {
    if (view_platform(v, platform) != kResultOk) return 1;
    v->display = XOpenDisplay(NULL);
    if (!v->display) return 1;
    Window child = XCreateSimpleWindow(v->display, (Window)(uintptr_t)parent, 0, 0, 320, 200, 0, 0,
                                       WhitePixel(v->display, DefaultScreen(v->display)));
    XMapWindow(v->display, child);
    XSync(v->display, False);
    return kResultOk;
}
static tresult view_remove(View* v) {
    if (v->display) XCloseDisplay(v->display); /* also destroys our child */
    v->display = NULL;
    return kResultOk;
}
static tresult view_size(View* v, int32_t* rect) {
    (void)v;
    rect[0] = rect[1] = 0;
    rect[2] = 320;
    rect[3] = 200;
    return kResultOk;
}
static tresult view_resize(View* v, int32_t* rect) { (void)v; (void)rect; return kResultOk; }
static tresult view_frame(View* v, void* frame) { (void)v; (void)frame; return kResultOk; }
static tresult view_fixed(View* v) { (void)v; return 1; }
static tresult view_wheel(View* v, float delta) { (void)v; (void)delta; return 1; }
static tresult view_key(View* v, uint16_t key, int16_t code, int16_t mods) { (void)v; (void)key; (void)code; (void)mods; return 1; }
static tresult view_focus(View* v, uint8_t focus) { (void)v; (void)focus; return kResultOk; }
static const void* VT_VIEW[] = {
    (void*)view_qi, (void*)view_addref, (void*)view_release,
    (void*)view_platform, (void*)view_attach, (void*)view_remove, (void*)view_wheel,
    (void*)view_key, (void*)view_key, (void*)view_size, (void*)view_resize,
    (void*)view_focus, (void*)view_frame, (void*)view_fixed, (void*)view_resize,
};
static void* make_view(void* s, const char* name) {
    (void)s;
    if (strcmp(name, "editor")) return NULL;
    View* v = calloc(1, sizeof(*v));
    if (v) { v->vt = VT_VIEW; v->refs = 1; }
    return v;
}

static const void* comp_vt[14];
static const void* ec_vt[18];
static const void* factory_vt[7];
static Slot bank_factory = { factory_vt, NULL };

static tresult bank_create(void* s, const char* cid, const char* iid, void** out) {
    tresult result = fac_createInstance(s, cid, iid, out);
    if (result == kResultOk) {
        Fixture* f = FX(*out);
        f->comp.vt = comp_vt;
        f->ec.vt = ec_vt;
#ifdef SLOOPER_FIXTURE_SILENT
        f->mo_rpn_msb = 1;
#endif
    }
    return result;
}

FX_API void* GetPluginFactory(void) {
    memcpy(comp_vt, VT_COMP, sizeof(comp_vt));
    comp_vt[12] = (void*)bank_set;
    comp_vt[13] = (void*)bank_get;
    memcpy(ec_vt, VT_EC, sizeof(ec_vt));
    ec_vt[17] = (void*)make_view;
    memcpy(factory_vt, VT_FAC, sizeof(factory_vt));
    factory_vt[6] = (void*)bank_create;
    return &bank_factory;
}
