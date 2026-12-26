/* Transport fixtures count events at the plugin boundary, in actual process blocks. */
#ifndef SLOOPER_V1650_MIDI_OBSERVER_H
#define SLOOPER_V1650_MIDI_OBSERVER_H
#include <stdint.h>

enum { OBS_ON, OBS_OFF, OBS_CLASH, OBS_PANIC, OBS_ON_AT, OBS_OFF_KEY,
       OBS_PEDAL_UP, OBS_CENTER, OBS_LEN };
typedef struct {
    uint32_t count[OBS_LEN];
    int on, panic;
} MidiObserver;

static void observe_midi(MidiObserver *o, uint8_t status, uint8_t key, uint8_t val, uint32_t at) {
    switch (status & 0xf0) {
    case 0x90:
        if (val != 0) {
            o->on = 1;
            o->count[OBS_ON]++;
            o->count[OBS_ON_AT] = at;
            break;
        }
        /* fall through */
    case 0x80:
        o->count[OBS_OFF]++;
        o->count[OBS_OFF_KEY] = ((status & 15) << 8) | key;
        break;
    case 0xb0:
        if (key == 120 || key == 123) {
            o->panic = 1;
            o->count[OBS_PANIC]++;
        }
        if ((key == 64 || key == 66) && val == 0) o->count[OBS_PEDAL_UP]++;
        break;
    case 0xe0:
        if (key == 0 && val == 64) o->count[OBS_CENTER]++;
        break;
    }
}

static void observe_midi_block_end(MidiObserver *o) {
    if (o->on && o->panic) o->count[OBS_CLASH]++;
    o->on = o->panic = 0;
}
#endif
