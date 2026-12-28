/* v1890 (card t_72cc7128): the sound engine shared by the VST2 and CLAP patch
 * fixtures. One sine voice, restarted by every note-on. `partial` multiplies
 * its frequency and is in NO parameter, so a host that copies only parameter
 * values gets the wrong pitch; `level` is a parameter. */
#include <math.h>
#include <stdint.h>

typedef struct {
    int32_t program;
    float level;
    float partial;
} V1890Patch;

typedef struct {
    V1890Patch patch;
    double phase, rate;
    int key; /* -1 = silent */
} V1890Voice;

#define V1890_PROGRAMS 4
static const V1890Patch V1890_FACTORY[V1890_PROGRAMS] = {
    {0, 0.5f, 1.0f}, {1, 0.25f, 2.0f}, {2, 0.75f, 3.0f}, {3, 0.375f, 5.0f}};

static void v1890_midi(V1890Voice *v, int status, int key, int vel) {
    if (status == 0x90 && vel > 0) {
        v->key = key;
        v->phase = 0.0;
    } else if ((status == 0x80 || status == 0x90) && key == v->key) {
        v->key = -1;
    }
}

static float v1890_next(V1890Voice *v) {
    if (v->key < 0)
        return 0.0f;
    float out = v->patch.level * (float)sin(6.283185307179586 * v->phase);
    v->phase += 440.0 * pow(2.0, (v->key - 69) / 12.0) * v->patch.partial / v->rate;
    v->phase -= floor(v->phase);
    return out;
}
