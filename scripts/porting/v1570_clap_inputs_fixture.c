// v1570 CLAP input-layout fixture (card t_122b9557): one effect per audio
// input layout, all sharing one process(). The host must present every
// declared input port at its declared channel count with readable memory
// behind every channel; unfed ports and channels must be silent.
//
//   com.slooper.fixture-in-multi  2 main, 2, 1, 6, <undescribable>
//   com.slooper.fixture-in-mono   1 main
//   com.slooper.fixture-in-wide   4 main, 4 non-main (the side-chain shape)
//   com.slooper.fixture-in-ports  65 ports     (over the host bound)
//   com.slooper.fixture-in-chans  1 x 257 ch   (over the host bound)
//
// Observers, read through params.get_value (hidden from pm_count):
//   id 10 audio_inputs_count of the last block          (-1 until processed)
//   id 11 ports presented at the declared channel count with every channel
//         pointer non-NULL, last block (undescribable = any count >= 1)
//   id 12 sum |x| over every UNFED channel, all blocks
//   id 13 process() calls
//   id 14 sum |x| over port 1, all blocks
//   id 15 frames where a fed channel of port 0 differs from its channel 0
//
// After measuring, process() writes 1.0 over every unfed channel: the next
// block must be silent again. OUT = port 0 channel 0.
//
// Test infrastructure for src/claphost.rs; MIT like the host.
// Build: scripts/porting/v1570_build_fixtures.sh -> tests/fixtures/v1570/.

#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <clap/clap.h>

#define UNDESCRIBABLE 0xFFFFFFFFu

typedef struct layout {
   clap_plugin_descriptor_t desc;
   uint32_t                 ports;
   uint32_t                 chans[5]; // ports past 4 repeat chans[4]
   bool                     side_chain; // port 1 is fed by the host
} layout_t;

#define DESC(ID, NAME)                                                        \
   {.clap_version = CLAP_VERSION_INIT, .id = ID, .name = NAME,                \
    .vendor = "slooper", .url = "https://github.com/actually-god/slooper",    \
    .version = "1.0.0", .description = "Input layout fixture",                \
    .features = s_features}

static const char *const s_features[] = {CLAP_PLUGIN_FEATURE_AUDIO_EFFECT, NULL};
static const layout_t s_layouts[] = {
   {DESC("com.slooper.fixture-in-multi", "Fixture In Multi"), 5, {2, 2, 1, 6, UNDESCRIBABLE}, false},
   {DESC("com.slooper.fixture-in-mono", "Fixture In Mono"), 1, {1}, false},
   {DESC("com.slooper.fixture-in-wide", "Fixture In Wide"), 2, {4, 4}, true},
   {DESC("com.slooper.fixture-in-ports", "Fixture In Ports"), 65, {2, 2, 2, 2, 2}, false},
   {DESC("com.slooper.fixture-in-chans", "Fixture In Chans"), 1, {257}, false},
};
#define LAYOUTS (sizeof(s_layouts) / sizeof(s_layouts[0]))

typedef struct fx {
   clap_plugin_t   plugin;
   const layout_t *layout;
   bool            active, processing;
   double          in_count, ports_ok, unfed_sum, blocks, port1_sum, main_diff;
} fx_t;

static fx_t *selfp(const clap_plugin_t *p) { return (fx_t *)p->plugin_data; }
static uint32_t declared(const layout_t *l, uint32_t k) { return l->chans[k < 4 ? k : 4]; }

static bool fx_init(const clap_plugin_t *p) { (void)p; return true; }
static void fx_destroy(const clap_plugin_t *p) { free(selfp(p)); }
static bool fx_activate(const clap_plugin_t *p, double sr, uint32_t lo, uint32_t hi) {
   (void)sr; (void)lo; (void)hi;
   selfp(p)->active = true;
   return true;
}
static void fx_deactivate(const clap_plugin_t *p) { selfp(p)->active = false; }
static bool fx_start(const clap_plugin_t *p) { selfp(p)->processing = true; return true; }
static void fx_stop(const clap_plugin_t *p) { selfp(p)->processing = false; }
static void fx_reset(const clap_plugin_t *p) { (void)p; }

static bool readable(const clap_audio_buffer_t *b) {
   if (!b->data32) return false;
   for (uint32_t c = 0; c < b->channel_count; c++)
      if (!b->data32[c]) return false;
   return true;
}

static bool fed(const layout_t *l, uint32_t port, uint32_t chan) {
   return (port == 0 && chan < 2) || (port == 1 && l->side_chain);
}

static clap_process_status fx_process(const clap_plugin_t *p, const clap_process_t *proc) {
   fx_t *f = selfp(p);
   if (!f->active || !f->processing) return CLAP_PROCESS_ERROR;
   f->blocks += 1;
   f->in_count = (double)proc->audio_inputs_count;
   double ok = 0;
   for (uint32_t k = 0; k < proc->audio_inputs_count; k++) {
      const clap_audio_buffer_t *b = &proc->audio_inputs[k];
      if (!readable(b)) continue;
      uint32_t want = k < f->layout->ports ? declared(f->layout, k) : 0;
      if (want == UNDESCRIBABLE ? b->channel_count >= 1 : b->channel_count == want) ok += 1;
      for (uint32_t c = 0; c < b->channel_count; c++) {
         for (uint32_t i = 0; i < proc->frames_count; i++) {
            float v = b->data32[c][i];
            double a = v < 0 ? -v : v;
            if (k == 1) f->port1_sum += a;
            if (!fed(f->layout, k, c)) f->unfed_sum += a;
            else if (k == 0 && v != b->data32[0][i]) f->main_diff += 1;
         }
      }
   }
   f->ports_ok = ok;

   if (proc->audio_outputs_count >= 1) {
      const clap_audio_buffer_t *in = proc->audio_inputs_count ? &proc->audio_inputs[0] : NULL;
      clap_audio_buffer_t *out = &proc->audio_outputs[0];
      bool have = in && readable(in) && in->channel_count > 0;
      for (uint32_t c = 0; c < out->channel_count; c++)
         for (uint32_t i = 0; i < proc->frames_count; i++)
            out->data32[c][i] = have ? in->data32[0][i] : 0.f;
   }

   for (uint32_t k = 0; k < proc->audio_inputs_count; k++) {
      const clap_audio_buffer_t *b = &proc->audio_inputs[k];
      if (!readable(b)) continue;
      for (uint32_t c = 0; c < b->channel_count; c++)
         if (!fed(f->layout, k, c))
            for (uint32_t i = 0; i < proc->frames_count; i++) b->data32[c][i] = 1.f;
   }
   return CLAP_PROCESS_CONTINUE;
}

static uint32_t ap_count(const clap_plugin_t *p, bool is_input) {
   return is_input ? selfp(p)->layout->ports : 1;
}
static bool ap_get(const clap_plugin_t *p, uint32_t idx, bool is_input,
                   clap_audio_port_info_t *info) {
   const layout_t *l = selfp(p)->layout;
   if (!info || idx >= (is_input ? l->ports : 1)) return false;
   uint32_t ch = is_input ? declared(l, idx) : 2;
   if (ch == UNDESCRIBABLE) return false;
   memset(info, 0, sizeof(*info));
   info->id = is_input ? idx : 100;
   info->channel_count = ch;
   info->flags = idx == 0 ? CLAP_AUDIO_PORT_IS_MAIN : 0;
   info->port_type = ch == 1 ? CLAP_PORT_MONO : ch == 2 ? CLAP_PORT_STEREO : NULL;
   info->in_place_pair = CLAP_INVALID_ID;
   snprintf(info->name, CLAP_NAME_SIZE, "%s %u", is_input ? "in" : "out", idx);
   return true;
}
static const clap_plugin_audio_ports_t s_audio_ports = {.count = ap_count, .get = ap_get};

// One ordinary parameter keeps the host's mirror non-empty.
static uint32_t pm_count(const clap_plugin_t *p) { (void)p; return 1; }
static bool pm_get_info(const clap_plugin_t *p, uint32_t idx, clap_param_info_t *info) {
   (void)p;
   if (!info || idx != 0) return false;
   memset(info, 0, sizeof(*info));
   info->id = 1;
   snprintf(info->name, CLAP_NAME_SIZE, "mode");
   info->flags = CLAP_PARAM_IS_AUTOMATABLE;
   info->max_value = 1.0;
   return true;
}
static bool pm_get_value(const clap_plugin_t *p, clap_id id, double *value) {
   const fx_t *f = selfp(p);
   if (!value) return false;
   switch (id) {
   case 1:  *value = 0.0; return true;
   case 10: *value = f->in_count; return true;
   case 11: *value = f->ports_ok; return true;
   case 12: *value = f->unfed_sum; return true;
   case 13: *value = f->blocks; return true;
   case 14: *value = f->port1_sum; return true;
   case 15: *value = f->main_diff; return true;
   default: return false;
   }
}
static bool pm_value_to_text(const clap_plugin_t *p, clap_id id, double v, char *out, uint32_t n) {
   (void)p; (void)id;
   return snprintf(out, n, "%g", v) > 0;
}
static bool pm_text_to_value(const clap_plugin_t *p, clap_id id, const char *text, double *v) {
   (void)p; (void)id;
   if (!text || !v) return false;
   *v = atof(text);
   return true;
}
static void pm_flush(const clap_plugin_t *p, const clap_input_events_t *in,
                     const clap_output_events_t *out) {
   (void)p; (void)in; (void)out;
}
static const clap_plugin_params_t s_params = {
   .count = pm_count, .get_info = pm_get_info, .get_value = pm_get_value,
   .value_to_text = pm_value_to_text, .text_to_value = pm_text_to_value,
   .flush = pm_flush,
};

static const void *fx_get_extension(const clap_plugin_t *p, const char *id) {
   (void)p;
   if (strcmp(id, CLAP_EXT_PARAMS) == 0) return &s_params;
   if (strcmp(id, CLAP_EXT_AUDIO_PORTS) == 0) return &s_audio_ports;
   return NULL;
}
static void fx_on_main_thread(const clap_plugin_t *p) { (void)p; }

static const clap_plugin_t *fx_create(const clap_plugin_factory_t *factory,
                                      const clap_host_t *host, const char *id) {
   (void)factory; (void)host;
   for (size_t i = 0; i < LAYOUTS; i++) {
      if (strcmp(id, s_layouts[i].desc.id) != 0) continue;
      fx_t *f = (fx_t *)calloc(1, sizeof(*f));
      if (!f) return NULL;
      f->layout = &s_layouts[i];
      f->in_count = f->ports_ok = -1.0;
      f->plugin = (clap_plugin_t){
         .desc = &s_layouts[i].desc, .plugin_data = f,
         .init = fx_init, .destroy = fx_destroy,
         .activate = fx_activate, .deactivate = fx_deactivate,
         .start_processing = fx_start, .stop_processing = fx_stop,
         .reset = fx_reset, .process = fx_process,
         .get_extension = fx_get_extension, .on_main_thread = fx_on_main_thread,
      };
      return &f->plugin;
   }
   return NULL;
}

static uint32_t factory_count(const clap_plugin_factory_t *f) { (void)f; return LAYOUTS; }
static const clap_plugin_descriptor_t *factory_desc(const clap_plugin_factory_t *f, uint32_t i) {
   (void)f;
   return i < LAYOUTS ? &s_layouts[i].desc : NULL;
}
static const clap_plugin_factory_t s_factory = {
   .get_plugin_count = factory_count,
   .get_plugin_descriptor = factory_desc,
   .create_plugin = fx_create,
};

static bool entry_init(const char *path) { (void)path; return true; }
static void entry_deinit(void) {}
static const void *entry_get_factory(const char *id) {
   return strcmp(id, CLAP_PLUGIN_FACTORY_ID) == 0 ? &s_factory : NULL;
}
CLAP_EXPORT const clap_plugin_entry_t clap_entry = {
   .clap_version = CLAP_VERSION_INIT,
   .init = entry_init,
   .deinit = entry_deinit,
   .get_factory = entry_get_factory,
};
