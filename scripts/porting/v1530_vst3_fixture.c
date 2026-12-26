/* Build the Linux editor-audio fixture from the repo root:
 * cc -O2 -fPIC -shared -o tests/fixtures/v1530/preview-vst3.so \
 *   scripts/porting/v1530_vst3_fixture.c -lX11
 * v66's plumbing plus a real XEmbed view. While the view is attached, the
 * instance that OWNS it renders a constant 0.25: the stand-in for a sample
 * preview button or on-screen keyboard inside a plugin window.
 */
#define GetPluginFactory v66_unused_factory
#include "v66_vst3_fixture.c"
#undef GetPluginFactory
#include <X11/Xlib.h>

typedef struct {
    const void** vt;
    uint32_t refs;
    Display* display;
    Fixture* owner; /* the instance this window belongs to */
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
    v->owner->mo_rpn_active = 1; /* the "preview button" is held */
    return kResultOk;
}
static tresult view_remove(View* v) {
    v->owner->mo_rpn_active = 0;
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
    if (strcmp(name, "editor")) return NULL;
    View* v = calloc(1, sizeof(*v));
    if (v) { v->vt = VT_VIEW; v->refs = 1; v->owner = FX(s); }
    return v;
}

static tresult preview_process(void* s, ProcessData* d) {
    tresult r = ap_process(s, d);
    if (d && FX(s)->mo_rpn_active) {
        for (int32_t b = 0; b < d->numOutputs; b++) {
            AudioBusBuffers* bus = (AudioBusBuffers*)d->outputs + b;
            float** ch = (float**)bus->channelBuffers;
            for (int32_t c = 0; c < bus->numChannels; c++)
                for (int32_t i = 0; ch && ch[c] && i < d->numSamples; i++) ch[c][i] = 0.25f;
        }
    }
    return r;
}

static const void* ap_vt[11];
static const void* ec_vt[18];
static const void* factory_vt[7];
static Slot preview_factory = { factory_vt, NULL };

static tresult preview_create(void* s, const char* cid, const char* iid, void** out) {
    tresult result = fac_createInstance(s, cid, iid, out);
    if (result == kResultOk) {
        Fixture* f = FX(*out);
        f->ap.vt = ap_vt;
        f->ec.vt = ec_vt;
    }
    return result;
}

FX_API void* GetPluginFactory(void) {
    memcpy(ap_vt, VT_AP, sizeof(ap_vt));
    ap_vt[9] = (void*)preview_process;
    memcpy(ec_vt, VT_EC, sizeof(ec_vt));
    ec_vt[17] = (void*)make_view;
    memcpy(factory_vt, VT_FAC, sizeof(factory_vt));
    factory_vt[6] = (void*)preview_create;
    return &preview_factory;
}
