// v1026 CLAP request_restart fixture (card t_3f2da7be). Two plugins, one file:
//   com.slooper.fixture-restart       stereo echo, static 1-in/1-out ports
//   com.slooper.fixture-restart-grow  same, but once its restart deactivates it
//                                     it declares a SECOND output port (the
//                                     audio-ports config changed across the
//                                     restart -> the host must park it, not
//                                     keep presenting stale buffer counts = UB)
// On its 3rd process() block the plugin calls host->request_restart ONCE (legal
// from the audio thread: the callback is thread-safe). Observers (hidden
// READONLY params, the v103 mechanism):
//   id 10 activates   id 11 deactivates   id 12 starts   id 13 stops
//   id 14 blocks      id 15 bad_blocks (process() while !active || !processing)
//   id 16 restart_calls
// process(): out port0 = sample-exact echo of in port0.
// Build: scripts/porting/v1026_build_fixtures.sh -> tests/fixtures/v1026/.
// Test infrastructure for src/claphost.rs; MIT like the host.

#include <math.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <clap/clap.h>

typedef struct rs_plugin {
   clap_plugin_t      plugin;
   const clap_host_t *host;
   bool               grow_variant, grown, active, processing, restart_sent;
   double             activates, deactivates, starts, stops, blocks, bad_blocks, restart_calls;
} rs_plugin_t;

static rs_plugin_t *selfp(const clap_plugin_t *p) { return (rs_plugin_t *)p->plugin_data; }
static bool fx_init(const clap_plugin_t *p) { (void)p; return true; }
static void fx_destroy(const clap_plugin_t *p) { free(selfp(p)); }

static bool fx_activate(const clap_plugin_t *p, double sr, uint32_t lo, uint32_t hi) {
   rs_plugin_t *f = selfp(p);
   (void)sr; (void)lo; (void)hi;
   f->active = true;
   f->activates += 1;
   return true;
}
static void fx_deactivate(const clap_plugin_t *p) {
   rs_plugin_t *f = selfp(p);
   f->active = false;
   f->deactivates += 1;
   if (f->grow_variant && f->restart_sent)
      f->grown = true; // port config changes while deactivated (spec-legal)
}
static bool fx_start(const clap_plugin_t *p) { rs_plugin_t *f = selfp(p); f->processing = true; f->starts += 1; return true; }
static void fx_stop(const clap_plugin_t *p) { rs_plugin_t *f = selfp(p); f->processing = false; f->stops += 1; }
static void fx_reset(const clap_plugin_t *p) { (void)p; }

static clap_process_status fx_process(const clap_plugin_t *p, const clap_process_t *proc) {
   rs_plugin_t *f = selfp(p);
   if (!f->active || !f->processing) {
      f->bad_blocks += 1;
      return CLAP_PROCESS_ERROR;
   }
   f->blocks += 1;
   if (f->blocks >= 3 && !f->restart_sent) {
      f->restart_sent = true;
      f->restart_calls += 1;
      f->host->request_restart(f->host);
   }
   const clap_audio_buffer_t *in = proc->audio_inputs_count > 0 ? &proc->audio_inputs[0] : NULL;
   if (proc->audio_outputs_count < 1)
      return CLAP_PROCESS_CONTINUE;
   clap_audio_buffer_t *out = &proc->audio_outputs[0];
   for (uint32_t c = 0; c < out->channel_count; c++) {
      float *dst = out->data32[c];
      if (!dst) continue;
      const float *m = (in && in->data32 && in->channel_count) ? in->data32[c % in->channel_count] : NULL;
      for (uint32_t i = 0; i < proc->frames_count; i++)
         dst[i] = m ? m[i] : 0.f;
   }
   return CLAP_PROCESS_CONTINUE;
}

//////////////////////////  audio ports  //////////////////////////////////

static uint32_t ap_count(const clap_plugin_t *p, bool is_input) {
   return is_input ? 1 : (selfp(p)->grown ? 2 : 1);
}
static bool ap_get(const clap_plugin_t *p, uint32_t idx, bool is_input, clap_audio_port_info_t *info) {
   (void)p;
   if (!info) return false;
   memset(info, 0, sizeof(*info));
   if (idx > (is_input ? 0u : 1u)) return false;
   info->id = (is_input ? 0 : 100) + idx;
   info->channel_count = 2;
   info->port_type = CLAP_PORT_STEREO;
   info->in_place_pair = CLAP_INVALID_ID;
   snprintf(info->name, CLAP_NAME_SIZE, "p%u", idx);
   info->flags = idx == 0 ? CLAP_AUDIO_PORT_IS_MAIN : 0;
   return true;
}
static const clap_plugin_audio_ports_t s_audio_ports = { .count = ap_count, .get = ap_get };

//////////////////////////  params (observers)  ///////////////////////////

static const char *OBS[] = {"activates", "deactivates", "starts", "stops", "blocks", "bad_blocks", "restart_calls"};
static uint32_t pm_count(const clap_plugin_t *p) { (void)p; return 8; }
static bool pm_get_info(const clap_plugin_t *p, uint32_t idx, clap_param_info_t *info) {
   (void)p;
   if (!info || idx > 7) return false;
   memset(info, 0, sizeof(*info));
   info->cookie = (void *)(uintptr_t)idx;
   if (idx == 0) {
      info->id = 1;
      snprintf(info->name, CLAP_NAME_SIZE, "mode");
      info->flags = CLAP_PARAM_IS_AUTOMATABLE;
      info->min_value = 0.0; info->max_value = 1.0;
      return true;
   }
   info->id = 9 + idx;
   snprintf(info->name, CLAP_NAME_SIZE, "%s", OBS[idx - 1]);
   info->flags = CLAP_PARAM_IS_HIDDEN | CLAP_PARAM_IS_READONLY;
   info->min_value = 0; info->max_value = 1e30;
   return true;
}
static bool pm_get_value(const clap_plugin_t *p, clap_id id, double *value) {
   rs_plugin_t *f = selfp(p);
   if (!value) return false;
   switch (id) {
   case 1:  *value = 0.5; return true;
   case 10: *value = f->activates; return true;
   case 11: *value = f->deactivates; return true;
   case 12: *value = f->starts; return true;
   case 13: *value = f->stops; return true;
   case 14: *value = f->blocks; return true;
   case 15: *value = f->bad_blocks; return true;
   case 16: *value = f->restart_calls; return true;
   default: *value = 0.0; return false;
   }
}
static bool pm_value_to_text(const clap_plugin_t *p, clap_id id, double v, char *o, uint32_t n) {
   (void)p; (void)id;
   return snprintf(o, n, "%g", v) > 0;
}
static bool pm_text_to_value(const clap_plugin_t *p, clap_id id, const char *t, double *v) {
   (void)p; (void)id;
   if (!v || !t) return false;
   *v = atof(t);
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
   (void)p;
   if (strcmp(id, CLAP_EXT_PARAMS) == 0) return &s_params;
   if (strcmp(id, CLAP_EXT_AUDIO_PORTS) == 0) return &s_audio_ports;
   return NULL;
}
static void fx_on_main_thread(const clap_plugin_t *p) { (void)p; }

static const char *FEATS[] = {CLAP_PLUGIN_FEATURE_AUDIO_EFFECT, NULL};
#define DESC(ID, NAME) { .clap_version = CLAP_VERSION_INIT, .id = ID, .name = NAME, \
   .vendor = "slooper", .url = "https://github.com/actually-god/slooper", .manual_url = NULL, \
   .support_url = NULL, .version = "1.0.0", .description = "request_restart fixture", .features = FEATS }
static const clap_plugin_descriptor_t s_descs[2] = {
   DESC("com.slooper.fixture-restart", "Fixture Restart"),
   DESC("com.slooper.fixture-restart-grow", "Fixture Restart Grow"),
};

static const clap_plugin_t *fx_create(const clap_plugin_factory_t *factory, const clap_host_t *host, const char *id) {
   (void)factory;
   int which = strcmp(id, s_descs[0].id) == 0 ? 0 : strcmp(id, s_descs[1].id) == 0 ? 1 : -1;
   if (which < 0) return NULL;
   rs_plugin_t *f = (rs_plugin_t *)calloc(1, sizeof(*f));
   if (!f) return NULL;
   f->grow_variant = which == 1;
   static const clap_plugin_t s_vtable = {
      .init = fx_init, .destroy = fx_destroy, .activate = fx_activate, .deactivate = fx_deactivate,
      .start_processing = fx_start, .stop_processing = fx_stop, .reset = fx_reset,
      .process = fx_process, .get_extension = fx_get_extension, .on_main_thread = fx_on_main_thread,
   };
   f->plugin = s_vtable;
   f->plugin.desc = &s_descs[which];
   f->plugin.plugin_data = f;
   f->host = host;
   return &f->plugin;
}

static uint32_t factory_count(const clap_plugin_factory_t *f) { (void)f; return 2; }
static const clap_plugin_descriptor_t *factory_desc(const clap_plugin_factory_t *f, uint32_t i) {
   (void)f;
   return i < 2 ? &s_descs[i] : NULL;
}
static const clap_plugin_factory_t s_factory = {
   .get_plugin_count = factory_count,
   .get_plugin_descriptor = factory_desc,
   .create_plugin = fx_create,
};
static bool entry_init(const char *plugin_path) { (void)plugin_path; return true; }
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
