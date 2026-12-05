// v270 SLOW CLAP fixture (card t_36d000e8): a deliberately slow-init audio
// effect — com.slooper.fixture-slow-v270 — used to prove the headless-load
// law: chain-add / restore must return to the GUI lane in <100 ms while
// dlopen/init proceeds on the plugin thread, and the row lands via
// poll_vst_opens + wake::ping.
//
// The delay lives in clap_plugin.init() and is read from
// SLOOPER_V270_DELAY_MS (default 400 ms, clamped 0..60000) so pins can
// stretch it. Everything else is the proven v261 side-chain shape
// (two input ports, observer params) — MIT like the host.
// Build: scripts/porting/v270_build_fixtures.sh -> tests/fixtures/v270/.
//
// (v261 header follows, kept for the port/observer documentation.)
// v261 CLAP side-chain fixture (card t_4f016777 half 2): one plugin,
// com.slooper.fixture-sc, that declares TWO input audio ports the way
// real side-chain CLAP plugins do (lsp-plugins, Surge XT):
//
//   port 0 "in"  2ch  CLAP_AUDIO_PORT_IS_MAIN   (the main signal)
//   port 1 "sc"  2ch  (non-main)                (the side-chain feed)
//
// process(): OUT = IN + 0.5 * SC per channel (the key is audible
// end-to-end; with fewer than two input buffers supplied it degrades to
// a pure echo — negative-polarity control), and tallies raw observers
// the pins read back through hidden READONLY probe params (the v103
// mechanism from clap_fixture.c):
//   id 10 "sc_sum"    sum |sc| * 1e6 over every SC buffer presented
//   id 11 "sc_blocks" blocks where a non-null SC buffer existed
//   id 12 "blocks"    every process() call (vacuity guard)
//
// This file is test infrastructure for src/claphost.rs; MIT like the host.
// Build: scripts/porting/v261_build_fixtures.sh -> tests/fixtures/v261/.

#include <math.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include <clap/clap.h>

/* ---- v270: the deliberate init delay (the fixture's whole point) ---- */
#if defined(_WIN32)
#include <windows.h>
static void v270_sleep_ms(long ms) { if (ms > 0) Sleep((DWORD)ms); }
#else
#include <time.h>
static void v270_sleep_ms(long ms) {
   if (ms <= 0) return;
   struct timespec ts;
   ts.tv_sec = ms / 1000;
   ts.tv_nsec = (long)(ms % 1000) * 1000000L;
   nanosleep(&ts, NULL);
}
#endif
static long v270_delay_ms(void) {
   const char *s = getenv("SLOOPER_V270_DELAY_MS");
   long d = s ? atol(s) : 400;
   if (d < 0) d = 0;
   if (d > 60000) d = 60000; // a poisoned env must never hang CI
   return d;
}

typedef struct sc_plugin {
   clap_plugin_t        plugin;
   const clap_host_t   *host;
   double               sample_rate;
   bool                 active;
   bool                 processing;
   // raw observers (probe params 10/11/12 — never scaled, never reset)
   double               sc_sum;
   int64_t              sc_blocks;
   int64_t              blocks;
} sc_plugin_t;

static sc_plugin_t *selfp(const clap_plugin_t *p) { return (sc_plugin_t *)p->plugin_data; }

static bool fx_init(const clap_plugin_t *p) {
   (void)p;
   // v270: the deliberate init cost — this is the window the host's GUI
   // lane must NOT wait on (the reported 5-10 s freeze).
   v270_sleep_ms(v270_delay_ms());
   return true;
}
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
   f->blocks++;

   const clap_audio_buffer_t *main_in =
      proc->audio_inputs_count > 0 ? &proc->audio_inputs[0] : NULL;
   const clap_audio_buffer_t *sc =
      proc->audio_inputs_count > 1 ? &proc->audio_inputs[1] : NULL;
   if (sc) {
      double acc = 0.0;
      for (uint32_t c = 0; c < sc->channel_count; c++) {
         const float *d = sc->data32 ? sc->data32[c] : NULL;
         if (!d) continue;
         for (uint32_t i = 0; i < proc->frames_count; i++)
            acc += d[i] < 0 ? -d[i] : d[i];
      }
      // Energy-gated, exactly like the VST3 twin: a zeroed but non-null
      // SC buffer must NOT count as a received key.
      if (acc > 0.0) f->sc_blocks++;
      f->sc_sum += acc * 1e6;
   }

   if (proc->audio_outputs_count < 1)
      return CLAP_PROCESS_CONTINUE;
   clap_audio_buffer_t *out = &proc->audio_outputs[0];
   for (uint32_t c = 0; c < out->channel_count; c++) {
      float *dst = out->data32[c];
      if (!dst) continue;
      const float *m = (main_in && main_in->data32)
                         ? main_in->data32[c % (main_in->channel_count ? main_in->channel_count : 1)]
                         : NULL;
      const float *k = (sc && sc->data32)
                         ? sc->data32[c % (sc->channel_count ? sc->channel_count : 1)]
                         : NULL;
      for (uint32_t i = 0; i < proc->frames_count; i++)
         dst[i] = (m ? m[i] : 0.f) + 0.5f * (k ? k[i] : 0.f);
   }
   return CLAP_PROCESS_CONTINUE;
}

//////////////////////////  audio ports  //////////////////////////////////

static uint32_t ap_count(const clap_plugin_t *p, bool is_input) {
   (void)p;
   return is_input ? 2 : 1;
}

static bool ap_get(const clap_plugin_t *p, uint32_t idx, bool is_input,
                   clap_audio_port_info_t *info) {
   (void)p;
   if (!info) return false;
   memset(info, 0, sizeof(*info));
   if (is_input) {
      if (idx > 1) return false;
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

// id 1  "mode"   plain 0..1 default 0.5 (keeps the mirror non-empty)
// id 10 "sc_sum", id 11 "sc_blocks", id 12 "blocks" — hidden READONLY.
static uint32_t pm_count(const clap_plugin_t *p) { (void)p; return 4; }

static bool pm_get_info(const clap_plugin_t *p, uint32_t idx, clap_param_info_t *info) {
   (void)p;
   if (!info || idx > 3) return false;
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
      snprintf(info->name, CLAP_NAME_SIZE, "sc_sum");
      info->flags = CLAP_PARAM_IS_HIDDEN | CLAP_PARAM_IS_READONLY;
      info->min_value = 0.0; info->max_value = 1e30;
      return true;
   case 2:
      info->id = 11;
      snprintf(info->name, CLAP_NAME_SIZE, "sc_blocks");
      info->flags = CLAP_PARAM_IS_HIDDEN | CLAP_PARAM_IS_READONLY;
      info->min_value = 0; info->max_value = 1e30;
      return true;
   default:
      info->id = 12;
      snprintf(info->name, CLAP_NAME_SIZE, "blocks");
      info->flags = CLAP_PARAM_IS_HIDDEN | CLAP_PARAM_IS_READONLY;
      info->min_value = 0; info->max_value = 1e30;
      return true;
   }
}

static bool pm_get_value(const clap_plugin_t *p, clap_id id, double *value) {
   sc_plugin_t *f = selfp(p);
   if (!value) return false;
   switch (id) {
   case 1:  *value = 0.5; return true;
   case 10: *value = f->sc_sum; return true;
   case 11: *value = (double)f->sc_blocks; return true;
   case 12: *value = (double)f->blocks; return true;
   default: *value = 0.0; return false;
   }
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
   .id = "com.slooper.fixture-slow-v270",
   .name = "V270 Slow CLAP",
   .vendor = "slooper",
   .url = "https://github.com/actually-god/slooper",
   .manual_url = NULL,
   .support_url = NULL,
   .version = "1.0.0",
   .description = "Deterministic side-chain input effect used by the slooper host pins",
   .features = (const char *[]){CLAP_PLUGIN_FEATURE_AUDIO_EFFECT, NULL},
};

static const clap_plugin_t *fx_create(const clap_plugin_factory_t *factory,
                                      const clap_host_t *host, const char *id) {
   (void)factory;
   if (strcmp(id, "com.slooper.fixture-slow-v270") != 0) return NULL;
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
