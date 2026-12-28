/* v1890 (card t_72cc7128): VST2 instrument whose patch is more than its
 * parameters. Built twice by v1890_build_fixtures.sh:
 *   v1890-program : four factory programs, no state chunk. Answers like Delay
 *                   Lama: 0 for "set program" and for a program's name.
 *   v1890-chunk   : named programs, a state chunk (effFlagsProgramChunks) and
 *                   a "preset" parameter
 * Unlike the w6 fixture every instance has its own state: the pins play a
 * live instance and its private copy side by side.
 *
 * Opcode 9000 + n stands for the plugin's own preset browser: it loads patch n
 * of a second bank, reachable by no program number, without telling the host.
 */
#include <stdlib.h>
#include <string.h>
#include "v1890_patch_voice.h"

#if defined(_WIN32)
#define EXPORT __declspec(dllexport)
#else
#define EXPORT __attribute__((visibility("default")))
#endif

typedef struct AEffect AEffect;
/* Mirrors vst2::api::AEffect (repr C), like w6_vst2_fixture.c. */
struct AEffect {
    int32_t magic;
    intptr_t (*dispatcher)(AEffect *, int32_t, int32_t, intptr_t, void *, float);
    void (*process)(AEffect *, float *const *, float *const *, int32_t);
    void (*setParameter)(AEffect *, int32_t, float);
    float (*getParameter)(AEffect *, int32_t);
    int32_t numPrograms, numParams, numInputs, numOutputs, flags;
    intptr_t reserved1, reserved2;
    int32_t initialDelay, realQualities, offQualities;
    float ioRatio;
    void *object, *user;
    int32_t uniqueId, version;
    void (*processReplacing)(AEffect *, float *const *, float *const *, int32_t);
    void (*processReplacingF64)(AEffect *, double *const *, double *const *, int32_t);
    unsigned char future[56];
};

typedef struct {
    int32_t type, byte_size, delta_frames, flags, note_length, note_offset;
    uint8_t midi[3];
} MidiEvent;
typedef struct {
    int32_t num_events;
    intptr_t reserved;
    MidiEvent *events[];
} Events;

#define MAX_EVENTS 256
typedef struct {
    AEffect fx;
    V1890Voice voice;
    V1890Patch saved; /* effGetChunk hands out plugin-owned memory */
    MidiEvent queue[MAX_EVENTS];
    int queued;
} Plugin;

static intptr_t dispatch(AEffect *e, int32_t op, int32_t index, intptr_t value, void *ptr, float opt) {
    Plugin *p = (Plugin *)e->object;
    (void)index;
    if (op >= 9000 && op < 9000 + V1890_PROGRAMS) {
        p->voice.patch.level = V1890_FACTORY[op - 9000].level * 0.8f;
        p->voice.patch.partial = V1890_FACTORY[op - 9000].partial + 0.5f;
        return 1;
    }
    switch (op) {
    case 1: /* effClose */
        free(p);
        return 0;
    case 2: /* effSetProgram: loads the factory version */
        if (value < 0 || value >= V1890_PROGRAMS)
            return -1;
        p->voice.patch = V1890_FACTORY[value];
        return 0;
    case 3: /* effGetProgram */
        return p->voice.patch.program;
    case 10: /* effSetSampleRate */
        p->voice.rate = opt;
        return 0;
#ifdef V1890_CHUNK
    case 5: /* the crate's GetCurrentPresetName, asked per index */
        strcpy((char *)ptr, "Program A");
        ((char *)ptr)[8] = (char)('A' + index);
        return 1;
    case 23: /* effGetChunk */
        p->saved = p->voice.patch;
        *(void **)ptr = &p->saved;
        return sizeof p->saved;
    case 24: /* effSetChunk */
        if (value != sizeof p->saved)
            return 0;
        memcpy(&p->voice.patch, ptr, sizeof p->saved);
        return 0; /* what JUCE answers after loading it */
#endif
    case 25: { /* effProcessEvents */
        const Events *ev = (const Events *)ptr;
        for (int i = 0; i < ev->num_events && p->queued < MAX_EVENTS; i++)
            if (ev->events[i]->type == 1)
                p->queue[p->queued++] = *ev->events[i];
        return 1;
    }
    case 35:
        return 2; /* category: synth */
    case 47:
        strcpy((char *)ptr, "slooper");
        return 1;
    case 48:
        strcpy((char *)ptr, "v1890 patch");
        return 1;
    case 58:
        return 2400;
    default:
        return 0;
    }
}

static void process(AEffect *e, float *const *in, float *const *out, int32_t frames) {
    Plugin *p = (Plugin *)e->object;
    (void)in;
    int next = 0;
    for (int32_t i = 0; i < frames; i++) {
        for (; next < p->queued && p->queue[next].delta_frames <= i; next++) {
            const uint8_t *m = p->queue[next].midi;
            v1890_midi(&p->voice, m[0] & 0xF0, m[1], m[2]);
        }
        out[0][i] = out[1][i] = v1890_next(&p->voice);
    }
    p->queued = 0;
}
static void process64(AEffect *e, double *const *in, double *const *out, int32_t frames) {
    (void)e; (void)in; (void)out; (void)frames;
}

/* 0 = level, 1 = preset. Writing the preset, even with the value it already
 * has, loads the factory version over the user's edits, as real plugins do. */
static void set_param(AEffect *e, int32_t i, float v) {
    Plugin *p = (Plugin *)e->object;
    if (i == 0)
        p->voice.patch.level = v;
    if (i == 1)
        p->voice.patch = V1890_FACTORY[(int)(v * (V1890_PROGRAMS - 1) + 0.5f)];
}
static float get_param(AEffect *e, int32_t i) {
    Plugin *p = (Plugin *)e->object;
    return i == 0 ? p->voice.patch.level : p->voice.patch.program / (float)(V1890_PROGRAMS - 1);
}

EXPORT void *VSTPluginMain(void *host) {
    (void)host;
    Plugin *p = (Plugin *)calloc(1, sizeof *p);
    p->voice.patch = V1890_FACTORY[0];
    p->voice.rate = 48000.0;
    p->voice.key = -1;
    AEffect *fx = &p->fx;
    fx->magic = 0x56737450; /* 'VstP' */
    fx->dispatcher = dispatch;
    fx->process = process;
    fx->setParameter = set_param;
    fx->getParameter = get_param;
    fx->numPrograms = V1890_PROGRAMS;
    fx->flags = 1 << 4 | 1 << 8; /* replacing, synth */
    fx->numParams = 1;
#ifdef V1890_CHUNK
    fx->flags |= 1 << 5; /* program chunks */
    fx->numParams = 2;
#endif
    fx->numOutputs = 2;
    fx->ioRatio = 1.0f;
    fx->object = p;
    fx->uniqueId = 0x31383930;
    fx->version = 1;
    fx->processReplacing = process;
    fx->processReplacingF64 = process64;
    return fx;
}
