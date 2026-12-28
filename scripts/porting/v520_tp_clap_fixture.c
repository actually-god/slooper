// v520 CLAP transport fixture (card t_d2de8ad2): one pass-through effect,
// com.slooper.fixture-tp, that RECORDS the clap_event_transport the host
// hands process() (NULL = counted). Probe params (hidden READONLY, the
// v103 mechanism):
//   id 20 "tempo_milli"  round(transport->tempo * 1000)
//   id 21 "sig_num"      tsig_num      id 22 "sig_den"  tsig_denom
//   id 23 "playing"      IS_PLAYING flag
//   id 24 "beats_milli"  round(song_pos_beats / 2^31 * 1000)
//   id 25 "null_blocks"  process() calls with transport == NULL
//   id 26 "blocks"       every process() call (vacuity guard)
//   id 27 "flags"        raw transport flags
// Build: scripts/porting/v520_build_fixtures.sh -> tests/fixtures/v520/.

#include <math.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <clap/clap.h>
#include "v1650_midi_observer.h"

typedef struct sc_plugin {
   clap_plugin_t        plugin;
   const clap_host_t   *host;
   double               sample_rate;
   bool                 active;
   bool                 processing;
   // raw observers (probe params 10/11/12 — never scaled, never reset)
   double               obs[8];
   MidiObserver         midi_obs;
} sc_plugin_t;

static sc_plugin_t *selfp(const clap_plugin_t *p) { return (sc_plugin_t *)p->plugin_data; }

static bool fx_init(const clap_plugin_t *p) { (void)p; return true; }
static void fx_destroy(const clap_plugin_t *p) { free(selfp(p)); }

static bool fx_activate(const clap_plugin_t *p, double sr, uint32_t lo, uint32_t hi) {
   sc_plugin_t *f = selfp(p);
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
   sc_plugin_t *f = selfp(p);
   if (!f->active || !f->processing)
      return CLAP_PROCESS_ERROR;
   f->obs[6] += 1.0;
   const clap_input_events_t *in = proc->in_events;
   for (uint32_t k = 0, n = in->size(in); k < n; ++k) {
      const clap_event_header_t *h = in->get(in, k);
      if (!h || h->space_id != CLAP_CORE_EVENT_SPACE_ID) continue;
      if (h->type == CLAP_EVENT_MIDI) {
         const clap_event_midi_t *m = (const clap_event_midi_t *)h;
         observe_midi(&f->midi_obs, m->data[0], m->data[1], m->data[2], h->time);
      } else if (h->type == CLAP_EVENT_NOTE_ON || h->type == CLAP_EVENT_NOTE_OFF) {
         const clap_event_note_t *note = (const clap_event_note_t *)h;
         observe_midi(&f->midi_obs, (h->type == CLAP_EVENT_NOTE_ON ? 0x90 : 0x80) | note->channel,
                      note->key, 1, h->time);
      }
   }
   observe_midi_block_end(&f->midi_obs);
   const clap_event_transport_t *tr = proc->transport;
   if (!tr) {
      f->obs[5] += 1.0;
   } else {
      f->obs[0] = floor(tr->tempo * 1000.0 + 0.5);
      f->obs[1] = tr->tsig_num;
      f->obs[2] = tr->tsig_denom;
      f->obs[3] = (tr->flags & CLAP_TRANSPORT_IS_PLAYING) ? 1.0 : 0.0;
      f->obs[4] = floor((double)tr->song_pos_beats / (double)CLAP_BEATTIME_FACTOR * 1000.0 + 0.5);
      f->obs[7] = (double)tr->flags;
   }
   const clap_audio_buffer_t *main_in =
      proc->audio_inputs_count > 0 ? &proc->audio_inputs[0] : NULL;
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
   return CLAP_PROCESS_CONTINUE;
}

//////////////////////////  audio ports  //////////////////////////////////

static uint32_t ap_count(const clap_plugin_t *p, bool is_input) {
   (void)p;
   return 1;
}

static bool ap_get(const clap_plugin_t *p, uint32_t idx, bool is_input,
                   clap_audio_port_info_t *info) {
   (void)p;
   if (!info) return false;
   memset(info, 0, sizeof(*info));
   if (is_input) {
      if (idx > 0) return false;
      info->id = idx;
      info->channel_count = 2;
      info->port_type = CLAP_PORT_STEREO;
      info->in_place_pair = CLAP_INVALID_ID;
      if (idx == 0) {
         snprintf(info->name, CLAP_NAME_SIZE, "in");
         info->flags = CLAP_AUDIO_PORT_IS_MAIN;
      } else {
         snprintf(info->name, CLAP_NAME_SIZE, "sc");
         info->flags = 0; // NON-MAIN: the side-chain feed port (the finding:
                         // CLAP carries SC audio on a declared non-main
                         // input port; clap.extensions.side-channels only
                         // labels streams and is absent from the vendored
                         // headers — docs/SIDECHAIN.md HOST SC BUS section).
      }
      return true;
   }
   if (idx != 0) return false;
   info->id = 100;
   info->channel_count = 2;
   info->flags = CLAP_AUDIO_PORT_IS_MAIN;
   info->port_type = CLAP_PORT_STEREO;
   info->in_place_pair = CLAP_INVALID_ID;
   snprintf(info->name, CLAP_NAME_SIZE, "out");
   return true;
}

static const clap_plugin_audio_ports_t s_audio_ports = { .count = ap_count, .get = ap_get };

//////////////////////////  params (observers)  ///////////////////////////

static const char *k_names[8] = {"tempo_milli", "sig_num", "sig_den", "playing",
                                 "beats_milli", "null_blocks", "blocks", "flags"};
static uint32_t pm_count(const clap_plugin_t *p) { (void)p; return 9 + OBS_LEN; }

static bool pm_get_info(const clap_plugin_t *p, uint32_t idx, clap_param_info_t *info) {
   (void)p;
   if (!info || idx >= 9 + OBS_LEN) return false;
   memset(info, 0, sizeof(*info));
   info->cookie = (void *)(uintptr_t)idx;
   if (idx == 0) {
      info->id = 1;
      snprintf(info->name, CLAP_NAME_SIZE, "mode");
      info->flags = CLAP_PARAM_IS_AUTOMATABLE;
      info->min_value = 0.0; info->max_value = 1.0;
      return true;
   }
   info->id = 19 + idx;
   if (idx <= 8) snprintf(info->name, CLAP_NAME_SIZE, "%s", k_names[idx - 1]);
   else snprintf(info->name, CLAP_NAME_SIZE, "midi_obs_%u", idx - 9);
   info->flags = CLAP_PARAM_IS_HIDDEN | CLAP_PARAM_IS_READONLY;
   info->min_value = 0.0; info->max_value = 1e30;
   return true;
}

static bool pm_get_value(const clap_plugin_t *p, clap_id id, double *value) {
   sc_plugin_t *f = selfp(p);
   if (!value) return false;
   if (id == 1) { *value = 0.5; return true; }
   if (id >= 20 && id <= 27) { *value = f->obs[id - 20]; return true; }
   if (id >= 28 && id < 28 + OBS_LEN) { *value = f->midi_obs.count[id - 28]; return true; }
   *value = 0.0;
   return false;
}
static bool pm_value_to_text(const clap_plugin_t *p, clap_id id, double value, char *out, uint32_t out_size) {
   (void)p; (void)id;
   return snprintf(out, out_size, "%g", value) > 0;
}
static bool pm_text_to_value(const clap_plugin_t *p, clap_id id, const char *text, double *value) {
   (void)p; (void)id;
   if (!text || !value) return false;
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
   .id = "com.slooper.fixture-tp",
   .name = "Fixture TP",
   .vendor = "slooper",
   .url = "https://github.com/actually-god/slooper",
   .manual_url = NULL,
   .support_url = NULL,
   .version = "1.0.0",
   .description = "Transport-recording effect used by the slooper host pins",
   .features = (const char *[]){CLAP_PLUGIN_FEATURE_AUDIO_EFFECT, NULL},
};

static const clap_plugin_t *fx_create(const clap_plugin_factory_t *factory,
                                      const clap_host_t *host, const char *id) {
   (void)factory;
   if (strcmp(id, "com.slooper.fixture-tp") != 0) return NULL;
   sc_plugin_t *f = (sc_plugin_t *)calloc(1, sizeof(*f));
   if (!f) return NULL;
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
