/* v1890 (card t_72cc7128): CLAP instrument whose patch is more than its
 * parameters: `partial` lives only in clap.state. A preset load
 * (clap.preset-load, load_key "0".."3") changes the patch without a
 * parameter event, like a plugin's own preset browser. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <clap/clap.h>
#include "v1890_patch_voice.h"

typedef struct {
    clap_plugin_t plugin;
    V1890Voice voice;
} Plugin;
static V1890Voice *voice(const clap_plugin_t *p) { return &((Plugin *)p->plugin_data)->voice; }

static bool yes(const clap_plugin_t *p) { (void)p; return true; }
static void nothing(const clap_plugin_t *p) { (void)p; }
static void destroy(const clap_plugin_t *p) { free(p->plugin_data); }
static bool activate(const clap_plugin_t *p, double rate, uint32_t lo, uint32_t hi) {
    (void)lo; (void)hi;
    voice(p)->rate = rate;
    return true;
}

static void event(V1890Voice *v, const clap_event_header_t *h) {
    if (h->space_id != CLAP_CORE_EVENT_SPACE_ID)
        return;
    if (h->type == CLAP_EVENT_NOTE_ON || h->type == CLAP_EVENT_NOTE_OFF) {
        const clap_event_note_t *n = (const clap_event_note_t *)h;
        v1890_midi(v, h->type == CLAP_EVENT_NOTE_ON ? 0x90 : 0x80, n->key, 100);
    } else if (h->type == CLAP_EVENT_PARAM_VALUE) {
        const clap_event_param_value_t *c = (const clap_event_param_value_t *)h;
        if (c->param_id == 7)
            v->patch.level = (float)c->value;
    }
}

static clap_process_status process(const clap_plugin_t *p, const clap_process_t *c) {
    V1890Voice *v = voice(p);
    uint32_t next = 0, n = c->in_events->size(c->in_events);
    for (uint32_t i = 0; i < c->frames_count; i++) {
        for (; next < n; next++) {
            const clap_event_header_t *h = c->in_events->get(c->in_events, next);
            if (h->time > i)
                break;
            event(v, h);
        }
        c->audio_outputs[0].data32[0][i] = c->audio_outputs[0].data32[1][i] = v1890_next(v);
    }
    return CLAP_PROCESS_CONTINUE;
}

static uint32_t port_count(const clap_plugin_t *p, bool input) { (void)p; return input ? 0 : 1; }
static bool port_get(const clap_plugin_t *p, uint32_t i, bool input, clap_audio_port_info_t *info) {
    (void)p;
    if (input || i)
        return false;
    memset(info, 0, sizeof *info);
    strcpy(info->name, "out");
    info->channel_count = 2;
    info->flags = CLAP_AUDIO_PORT_IS_MAIN;
    info->port_type = CLAP_PORT_STEREO;
    info->in_place_pair = CLAP_INVALID_ID;
    return true;
}
static const clap_plugin_audio_ports_t PORTS = {port_count, port_get};

static uint32_t param_count(const clap_plugin_t *p) { (void)p; return 1; }
static bool param_info(const clap_plugin_t *p, uint32_t i, clap_param_info_t *info) {
    (void)p;
    if (i)
        return false;
    memset(info, 0, sizeof *info);
    info->id = 7;
    strcpy(info->name, "level");
    info->flags = CLAP_PARAM_IS_AUTOMATABLE;
    info->max_value = 1.0;
    info->default_value = V1890_FACTORY[0].level;
    return true;
}
static bool param_value(const clap_plugin_t *p, clap_id id, double *out) {
    *out = voice(p)->patch.level;
    return id == 7;
}
static bool param_text(const clap_plugin_t *p, clap_id id, double v, char *out, uint32_t cap) {
    (void)p; (void)id;
    return snprintf(out, cap, "%g", v) > 0;
}
static bool param_parse(const clap_plugin_t *p, clap_id id, const char *s, double *v) {
    (void)p; (void)id;
    *v = atof(s);
    return true;
}
static void param_flush(const clap_plugin_t *p, const clap_input_events_t *in, const clap_output_events_t *out) {
    (void)out;
    for (uint32_t i = 0; i < in->size(in); i++)
        event(voice(p), in->get(in, i));
}
static const clap_plugin_params_t PARAMS = {param_count, param_info, param_value, param_text, param_parse, param_flush};

static bool save(const clap_plugin_t *p, const clap_ostream_t *s) {
    return s->write(s, &voice(p)->patch, sizeof(V1890Patch)) == sizeof(V1890Patch);
}
static bool load(const clap_plugin_t *p, const clap_istream_t *s) {
    V1890Patch got;
    if (s->read(s, &got, sizeof got) != sizeof got)
        return false;
    voice(p)->patch = got;
    return true;
}
static const clap_plugin_state_t STATE = {save, load};

static bool from_location(const clap_plugin_t *p, uint32_t kind, const char *location, const char *key) {
    (void)kind; (void)location;
    if (!key || key[0] < '0' || key[0] >= '0' + V1890_PROGRAMS)
        return false;
    voice(p)->patch = V1890_FACTORY[key[0] - '0'];
    return true;
}
static const clap_plugin_preset_load_t PRESETS = {from_location};

static const void *extension(const clap_plugin_t *p, const char *id) {
    (void)p;
    if (!strcmp(id, CLAP_EXT_AUDIO_PORTS)) return &PORTS;
    if (!strcmp(id, CLAP_EXT_PARAMS)) return &PARAMS;
    if (!strcmp(id, CLAP_EXT_STATE)) return &STATE;
    if (!strcmp(id, CLAP_EXT_PRESET_LOAD)) return &PRESETS;
    return NULL;
}

static const char *const FEATURES[] = {CLAP_PLUGIN_FEATURE_INSTRUMENT, NULL};
static const clap_plugin_descriptor_t DESC = {
    .clap_version = CLAP_VERSION_INIT,
    .id = "com.slooper.fixture-patch",
    .name = "Fixture Patch",
    .vendor = "slooper",
    .url = "", .manual_url = "", .support_url = "",
    .version = "1",
    .description = "Instrument whose preset is not in its parameters",
    .features = FEATURES,
};

static uint32_t factory_count(const clap_plugin_factory_t *f) { (void)f; return 1; }
static const clap_plugin_descriptor_t *factory_desc(const clap_plugin_factory_t *f, uint32_t i) {
    (void)f;
    return i ? NULL : &DESC;
}
static const clap_plugin_t *factory_create(const clap_plugin_factory_t *f, const clap_host_t *host, const char *id) {
    (void)f; (void)host;
    if (strcmp(id, DESC.id))
        return NULL;
    Plugin *p = (Plugin *)calloc(1, sizeof *p);
    p->voice.patch = V1890_FACTORY[0];
    p->voice.rate = 48000.0;
    p->voice.key = -1;
    p->plugin = (clap_plugin_t){
        .desc = &DESC, .plugin_data = p, .init = yes, .destroy = destroy, .activate = activate,
        .deactivate = nothing, .start_processing = yes, .stop_processing = nothing, .reset = nothing,
        .process = process, .get_extension = extension, .on_main_thread = nothing};
    return &p->plugin;
}
static const clap_plugin_factory_t FACTORY = {factory_count, factory_desc, factory_create};

static bool entry_init(const char *path) { (void)path; return true; }
static void entry_deinit(void) {}
static const void *entry_factory(const char *id) { return strcmp(id, CLAP_PLUGIN_FACTORY_ID) ? NULL : &FACTORY; }
CLAP_EXPORT const clap_plugin_entry_t clap_entry = {CLAP_VERSION_INIT, entry_init, entry_deinit, entry_factory};
