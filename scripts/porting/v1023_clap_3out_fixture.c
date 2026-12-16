// v1023 CLAP 3-output-port fixture (card t_18c8b380): one plugin,
// com.slooper.fixture-3out, that declares THREE output audio ports — the
// topology class the pre-v1023 host mis-sized:
//
//   port 0 "out"   2ch  CLAP_AUDIO_PORT_IS_MAIN   (drained by the host)
//   port 1 "aux1"  2ch  (non-main; host presents a silent buffer)
//   port 2 "aux2"  2ch  (non-main; host presents a silent buffer)
//
// clap process.h: "Audio buffers, they must have the same count as specified
// by clap_plugin_audio_ports->count(). The index maps to
// clap_plugin_audio_ports->get()." Pre-v1023 the host passed
// audio_outputs_count = 1 + ONE buffer regardless: a plugin indexing
// audio_outputs[k] for a declared port k >= 1 read/wrote past the host's
// single entry (UB — the output-side twin of the v1021 input class).
//
// This fixture records what the host ACTUALLY presented; the pins read it
// back through hidden READONLY probe params (the v103 mechanism from
// clap_fixture.c):
//   id 10 "out_count"      proc->audio_outputs_count of the last block (-1 init)
//   id 11 "extra_writable" entries k>=1 presented with data32 != NULL AND
//                          channel_count > 0 (-1 init; expect 2 after the fix)
//   id 12 "main_sum"       sum |input port0| * 1e6 over every block
//   id 13 "blocks"         every process() call (vacuity guard)
//   id 14 "aux_writes"     samples this plugin wrote into ports k>=1
//   id 15 "extra_bad"      entries k>=1 presented with data32 == NULL OR
//                          channel_count == 0 (expect 0 after the fix — a
//                          DECLARED port must arrive as a real silent buffer:
//                          the plugin WRITES outputs, and a null-data
//                          descriptor there segfaults every descriptor-
//                          trusting plugin; the v1021 INPUT side could use
//                          null-data because the plugin only READS there)
//
// process(): OUT port0 = sample-exact echo of input port0 (the drain proof —
// the host takes port0's L back out of stage_ol); ports 1-2 receive this
// plugin's own constant writes, which the host must NEVER drain (the echo
// assertion in the pin proves no aux energy leaks into the main output).
//
// This file is test infrastructure for src/claphost.rs; MIT like the host.
// Build: scripts/porting/v1023_build_fixtures.sh -> tests/fixtures/v1023/.

#include <math.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <clap/clap.h>

typedef struct out3_plugin {
   clap_plugin_t        plugin;
   const clap_host_t   *host;
   double               sample_rate;
   bool                 active;
   bool                 processing;
   // raw observers (probe params 10-15 — never scaled, never reset)
   double               out_count;      // -1 until the first process call
   double               extra_writable; // -1 until the first process call
   double               main_sum;
   int64_t              blocks;
   double               aux_writes;     // samples written into ports k>=1
   double               extra_bad;      // null-data / zero-channel extra entries
} out3_plugin_t;

static out3_plugin_t *selfp(const clap_plugin_t *p) { return (out3_plugin_t *)p->plugin_data; }

static bool fx_init(const clap_plugin_t *p) { (void)p; return true; }
static void fx_destroy(const clap_plugin_t *p) { free(selfp(p)); }

static bool fx_activate(const clap_plugin_t *p, double sr, uint32_t lo, uint32_t hi) {
   out3_plugin_t *f = selfp(p);
   (void)lo; (void)hi;
   f->sample_rate = sr > 1.0 ? sr : 44100.0;
   f->active = true;
   return true;
}
static void fx_deactivate(const clap_plugin_t *p) { selfp(p)->active = false; }
static bool fx_start(const clap_plugin_t *p) { selfp(p)->processing = true; return true; }
static void fx_stop(const clap_plugin_t *p) { selfp(p)->processing = false; }
static void fx_reset(const clap_plugin_t *p) { (void)p; }

static clap_process_status fx_process(const clap_plugin_t *p, const clap_process_t *proc) {
   out3_plugin_t *f = selfp(p);
   if (!f->active || !f->processing)
      return CLAP_PROCESS_ERROR;
   f->blocks++;
   f->out_count = (double)proc->audio_outputs_count;

   // Every declared port past the main one must arrive as a REAL writable
   // silent buffer (the v1023 contract — see the extra_bad doc above).
   int64_t writable = 0, bad = 0;
   for (uint32_t k = 1; k < proc->audio_outputs_count; k++) {
      const clap_audio_buffer_t *b = &proc->audio_outputs[k];
      if (b->data32 != NULL && b->channel_count > 0)
         writable++;
      else
         bad++;
   }
   f->extra_writable = (double)writable;
   f->extra_bad = (double)bad;

   const clap_audio_buffer_t *main_in =
      proc->audio_inputs_count > 0 ? &proc->audio_inputs[0] : NULL;
   if (main_in && main_in->data32) {
      double acc = 0.0;
      for (uint32_t c = 0; c < main_in->channel_count; c++) {
         const float *d = main_in->data32[c];
         if (!d) continue;
         for (uint32_t i = 0; i < proc->frames_count; i++)
            acc += d[i] < 0 ? -d[i] : d[i];
      }
      f->main_sum += acc * 1e6;
   }

   // Port 0: sample-exact echo of the main input (the drain proof).
   if (proc->audio_outputs_count < 1)
      return CLAP_PROCESS_CONTINUE;
   clap_audio_buffer_t *out = &proc->audio_outputs[0];
   for (uint32_t c = 0; c < out->channel_count; c++) {
      float *dst = out->data32[c];
      if (!dst) continue;
      const float *m = (main_in && main_in->data32)
                         ? main_in->data32[c % (main_in->channel_count ? main_in->channel_count : 1)]
                         : NULL;
      for (uint32_t i = 0; i < proc->frames_count; i++)
         dst[i] = m ? m[i] : 0.f;
   }

   // Ports 1+: WRITE this plugin's own constants into every presented extra
   // output, bounded by the buffer's OWN channel_count (a host that
   // under-declares a port never gets overrun). The host must never drain
   // these — the pin's echo assertion catches any leak into the main output.
   const float aux_val[2] = {0.25f, -0.5f};
   for (uint32_t k = 1; k < proc->audio_outputs_count; k++) {
      clap_audio_buffer_t *b = &proc->audio_outputs[k];
      uint32_t wc = b->channel_count < 2 ? b->channel_count : 2; // min(declared 2, presented)
      if (!b->data32 || wc == 0) continue;
      for (uint32_t c = 0; c < wc; c++) {
         float *dst = b->data32[c];
         if (!dst) continue;
         for (uint32_t i = 0; i < proc->frames_count; i++)
            dst[i] = aux_val[(k - 1) % 2];
         f->aux_writes += (double)proc->frames_count;
      }
   }
   return CLAP_PROCESS_CONTINUE;
}

//////////////////////////  audio ports  //////////////////////////////////

static uint32_t ap_count(const clap_plugin_t *p, bool is_input) {
   (void)p;
   return is_input ? 1 : 3;
}

static bool ap_get(const clap_plugin_t *p, uint32_t idx, bool is_input,
                   clap_audio_port_info_t *info) {
   (void)p;
   if (!info) return false;
   memset(info, 0, sizeof(*info));
   if (is_input) {
      if (idx != 0) return false;
      info->id = idx;
      info->channel_count = 2;
      info->port_type = CLAP_PORT_STEREO;
      info->in_place_pair = CLAP_INVALID_ID;
      snprintf(info->name, CLAP_NAME_SIZE, "in");
      info->flags = CLAP_AUDIO_PORT_IS_MAIN;
      return true;
   }
   if (idx > 2) return false;
   info->id = 100 + idx;
   info->channel_count = 2;
   info->port_type = CLAP_PORT_STEREO;
   info->in_place_pair = CLAP_INVALID_ID;
   if (idx == 0) {
      snprintf(info->name, CLAP_NAME_SIZE, "out");
      info->flags = CLAP_AUDIO_PORT_IS_MAIN;
   } else {
      snprintf(info->name, CLAP_NAME_SIZE, idx == 1 ? "aux1" : "aux2");
      info->flags = 0; // NON-MAIN: host presents a silent buffer, never drains
   }
   return true;
}

static const clap_plugin_audio_ports_t s_audio_ports = { .count = ap_count, .get = ap_get };

//////////////////////////  params (observers)  ///////////////////////////

// id 1  "mode"   plain 0..1 default 0.5 (keeps the mirror non-empty)
// id 10-15 observers — hidden READONLY.
static uint32_t pm_count(const clap_plugin_t *p) { (void)p; return 7; }

static bool pm_get_info(const clap_plugin_t *p, uint32_t idx, clap_param_info_t *info) {
   (void)p;
   if (!info || idx > 6) return false;
   memset(info, 0, sizeof(*info));
   info->cookie = (void *)(uintptr_t)idx;
   switch (idx) {
   case 0:
      info->id = 1;
      snprintf(info->name, CLAP_NAME_SIZE, "mode");
      info->flags = CLAP_PARAM_IS_AUTOMATABLE;
      info->min_value = 0.0; info->max_value = 1.0;
      return true;
   case 1:
      info->id = 10;
      snprintf(info->name, CLAP_NAME_SIZE, "out_count");
      info->flags = CLAP_PARAM_IS_HIDDEN | CLAP_PARAM_IS_READONLY;
      info->min_value = -1.0; info->max_value = 1e30;
      return true;
   case 2:
      info->id = 11;
      snprintf(info->name, CLAP_NAME_SIZE, "extra_writable");
      info->flags = CLAP_PARAM_IS_HIDDEN | CLAP_PARAM_IS_READONLY;
      info->min_value = -1.0; info->max_value = 1e30;
      return true;
   case 3:
      info->id = 12;
      snprintf(info->name, CLAP_NAME_SIZE, "main_sum");
      info->flags = CLAP_PARAM_IS_HIDDEN | CLAP_PARAM_IS_READONLY;
      info->min_value = 0.0; info->max_value = 1e30;
      return true;
   case 4:
      info->id = 13;
      snprintf(info->name, CLAP_NAME_SIZE, "blocks");
      info->flags = CLAP_PARAM_IS_HIDDEN | CLAP_PARAM_IS_READONLY;
      info->min_value = 0; info->max_value = 1e30;
      return true;
   case 5:
      info->id = 14;
      snprintf(info->name, CLAP_NAME_SIZE, "aux_writes");
      info->flags = CLAP_PARAM_IS_HIDDEN | CLAP_PARAM_IS_READONLY;
      info->min_value = 0; info->max_value = 1e30;
      return true;
   default:
      info->id = 15;
      snprintf(info->name, CLAP_NAME_SIZE, "extra_bad");
      info->flags = CLAP_PARAM_IS_HIDDEN | CLAP_PARAM_IS_READONLY;
      info->min_value = 0; info->max_value = 1e30;
      return true;
   }
}

static bool pm_get_value(const clap_plugin_t *p, clap_id id, double *value) {
   out3_plugin_t *f = selfp(p);
   if (!value) return false;
   switch (id) {
   case 1:  *value = 0.5; return true;
   case 10: *value = f->out_count; return true;
   case 11: *value = f->extra_writable; return true;
   case 12: *value = f->main_sum; return true;
   case 13: *value = (double)f->blocks; return true;
   case 14: *value = f->aux_writes; return true;
   case 15: *value = f->extra_bad; return true;
   default: *value = 0.0; return false;
   }
}
static bool pm_value_to_text(const clap_plugin_t *p, clap_id id, double value, char *out, uint32_t out_size) {
   (void)p; (void)id;
   return snprintf(out, out_size, "%g", value) > 0;
}
static bool pm_text_to_value(const clap_plugin_t *p, clap_id id, const char *text, double *value) {
   (void)p; (void)id;
   if (!value || !text) return false;
   *value = atof(text);
   return true;
}
static void pm_flush(const clap_plugin_t *p, const clap_input_events_t *in, const clap_output_events_t *out) {
   (void)p; (void)in; (void)out;
}

static const clap_plugin_params_t s_params = {
   .count = pm_count, .get_info = pm_get_info, .get_value = pm_get_value,
   .value_to_text = pm_value_to_text, .text_to_value = pm_text_to_value,
   .flush = pm_flush,
};

//////////////////////////  dispatch + factory  ///////////////////////////

static const void *fx_get_extension(const clap_plugin_t *p, const char *id) {
   if (strcmp(id, CLAP_EXT_PARAMS) == 0) return &s_params;
   if (strcmp(id, CLAP_EXT_AUDIO_PORTS) == 0) return &s_audio_ports;
   return NULL;
}
static void fx_on_main_thread(const clap_plugin_t *p) { (void)p; }

static const clap_plugin_descriptor_t s_desc = {
   .clap_version = CLAP_VERSION_INIT,
   .id = "com.slooper.fixture-3out",
   .name = "Fixture 3Out",
   .vendor = "slooper",
   .url = "https://github.com/actually-god/slooper",
   .manual_url = NULL,
   .support_url = NULL,
   .version = "1.0.0",
   .description = "Three-output-port CLAP effect used by the slooper host pins",
   .features = (const char *[]){CLAP_PLUGIN_FEATURE_AUDIO_EFFECT, NULL},
};

static const clap_plugin_t *fx_create(const clap_plugin_factory_t *factory,
                                      const clap_host_t *host, const char *id) {
   (void)factory;
   if (strcmp(id, "com.slooper.fixture-3out") != 0) return NULL;
   out3_plugin_t *f = (out3_plugin_t *)calloc(1, sizeof(*f));
   if (!f) return NULL;
   f->out_count = -1.0;      // sentinels: "never observed" — a fixture that
   f->extra_writable = -1.0; // never ran can never accidentally pass a pin
   static const clap_plugin_t s_vtable = {
      .desc = &s_desc,
      .init = fx_init,
      .destroy = fx_destroy,
      .activate = fx_activate,
      .deactivate = fx_deactivate,
      .start_processing = fx_start,
      .stop_processing = fx_stop,
      .reset = fx_reset,
      .process = fx_process,
      .get_extension = fx_get_extension,
      .on_main_thread = fx_on_main_thread,
   };
   f->plugin = s_vtable;
   f->plugin.plugin_data = f;
   f->host = host;
   return &f->plugin;
}

static uint32_t factory_count(const clap_plugin_factory_t *f) { (void)f; return 1; }
static const clap_plugin_descriptor_t *factory_desc(const clap_plugin_factory_t *f, uint32_t i) {
   (void)f;
   return i == 0 ? &s_desc : NULL;
}
static const clap_plugin_factory_t s_factory = {
   .get_plugin_count = factory_count,
   .get_plugin_descriptor = factory_desc,
   .create_plugin = fx_create,
};

static bool g_inited = false;
static bool entry_init(const char *plugin_path) { (void)plugin_path; g_inited = true; return true; }
static void entry_deinit(void) { g_inited = false; }
static const void *entry_get_factory(const char *id) {
   if (strcmp(id, CLAP_PLUGIN_FACTORY_ID) == 0) return &s_factory;
   return NULL;
}

CLAP_EXPORT const clap_plugin_entry_t clap_entry = {
   .clap_version = CLAP_VERSION_INIT,
   .init = entry_init,
   .deinit = entry_deinit,
   .get_factory = entry_get_factory,
};