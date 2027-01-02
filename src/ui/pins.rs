// Included at ui module scope under cfg(test) to keep the existing module paths.
// Append one complete registration line per new standalone pin file; the union
// merge driver can then keep both concurrent additions without splitting a mod.

// v405: the `.slscript` runner pins seed private App fields, so they live under ui.
#[path = "../mcp/script/tests.rs"] mod v405_script_pins;

// v3020: docking a window never resizes the dock edge.
#[path = "v3020_dock_thickness_tests.rs"] mod v3020_dock_thickness_pins;

// v2230: test apps do not scan the installed plugin folders.
#[path = "v2230_scan_dirs_tests.rs"] mod v2230_scan_dirs_pins;

// v3380: a roll preview starts wherever the two playback bars are.
#[path = "v3380_roll_preview_app_tests.rs"] mod v3380_roll_preview_app_pins;

// v500: script-FX automation / value-bind native-range pins (private App fields).
#[path = "v500_fx_native_range_tests.rs"] mod v500_fx_native_range_pins;

// v507: script-synth automation / value-bind native-range pins (private App fields).
#[path = "v507_synth_native_range_tests.rs"] mod v507_synth_native_range_pins;

// v711: chain-window latency readout pins (private App fields + frame()).
#[path = "v711_chain_latency_tests.rs"] mod v711_chain_latency_pins;
// v1027: chain-window header consolidation pins (private App fields + frame()).
#[path = "v1027_chain_header_tests.rs"] mod v1027_chain_header_pins;
// v1066: shared plugin-folders renderer pins (chain window + synth picker).
#[path = "v1066_plugin_folders_tests.rs"] mod v1066_plugin_folders_pins;
// v2700: FX chain windows stay open side by side.
#[path = "v2700_many_chain_windows_tests.rs"] mod v2700_many_chain_windows_pins;
// v1032: chain / synth picker / rack overlap sweep pins.
#[path = "v1032_panels_overlap_tests.rs"] mod v1032_panels_overlap_pins;

// v1039: SYNTHS picker caption and scan status share one row.
#[path = "v1039_synth_pick_header_tests.rs"] mod v1039_synth_pick_header_pins;
// v1071: chain window shared-scroll pins.
#[path = "v1071_chain_scroll_tests.rs"] mod v1071_chain_scroll_pins;
// v1073: asset rack shared-scroll pins.
#[path = "v1073_rack_scroll_tests.rs"] mod v1073_rack_scroll_pins;

// v513: main-GUI control-style token pins (private App fields).
#[path = "v513_main_style_tests.rs"] mod v513_main_style_pins;

// v514: main-GUI row alignment pins (private App fields).
#[path = "v514_main_align_tests.rs"] mod v514_main_align_pins;

// v1006 (card t_2fc37f4b): a failed config save must reach the user
// (status line), not just stderr.
#[path = "v1006_config_save_tests.rs"] mod v1006_config_save_pins;

// v1008: native synth/sampler/drum header-row consolidation pins (card t_1c0dff76).
#[path = "v1008_header_tests.rs"] mod v1008_header_pins;

// v1034: native effect window header-row consolidation pins (card t_11da752f).
#[path = "v1034_native_fx_header_tests.rs"] mod v1034_native_fx_header_pins;

// v1045: native effect window overlap sweep pins (card t_32d82606).
#[path = "v1045_native_fx_overlap_tests.rs"] mod v1045_native_fx_overlap_pins;

// v1093: native synth/sampler/drum window scroll pins (card t_4c63c928).
#[path = "v1093_native_synth_scroll_tests.rs"] mod v1093_native_synth_scroll_pins;

// v1106: native synth kit pad-velocity clip pins (card t_e64e83c3).
#[path = "v1106_kit_velocity_tests.rs"] mod v1106_kit_velocity_pins;

// v1046: native effect window scroll pins (card t_e3f1c6f5).
#[path = "v1046_native_fx_scroll_tests.rs"] mod v1046_native_fx_scroll_pins;

#[path = "v1229_chorus_history_tests.rs"] mod v1229_chorus_history_pins;

// v1065: native effect window control-style pins (card t_747a4ba4).
#[path = "v1065_native_fx_style_tests.rs"] mod v1065_native_fx_style_pins;

// v1066: native effect window label/control alignment pins (card t_82fc8c0e).
#[path = "v1066_native_fx_align_tests.rs"] mod v1066_native_fx_align_pins;

// v1031: file-dialog header-row consolidation pins (card t_c2a4e250).
#[path = "v1031_file_header_tests.rs"] mod v1031_header_pins;

// v1041 (card t_0bc54562): asset rack body-header consolidation pins.
#[path = "v1041_rack_header_tests.rs"] mod v1041_rack_header_pins;

// v1033: file-dialogs overlap sweep pins (card t_fefd1954).
#[path = "v1033_file_dialogs_overlap_tests.rs"] mod v1033_overlap_pins;
// v3760: the format dropdown of the export window has a search box.
#[path = "v3760_export_format_search_tests.rs"] mod v3760_export_format_search_pins;

// v1054 (card t_f94e8b7f): roll hint hover names the sweep's legacy-glide case.
#[path = "v1054_sweep_hover_tests.rs"] mod v1054_sweep_hover_pins;

// v1068 (card t_aa6b2b50): space_echo knob captions never overlap.
#[path = "v1068_space_echo_caption_tests.rs"] mod v1068_space_echo_caption_pins;

// v1074 (card t_2d212502): synth picker shared-scroll pins.
#[path = "v1074_synth_pick_scroll_tests.rs"] mod v1074_synth_pick_scroll_pins;

// v1086: native synth kit toolbar overlap pin (t_a17e16ce).
#[path = "v1086_synth_kit_tests.rs"] mod v1086_synth_kit_pins;

// v1098: native instrument control styling pins (card t_d83b3ccd).
#[path = "v1098_native_synth_style_tests.rs"] mod v1098_native_synth_style_pins;

#[path = "v1135_native_synth_align_tests.rs"] mod v1135_native_synth_align_pins;
#[path = "v1163_sample_stretch_range_tests.rs"] mod v1163_sample_stretch_range_pins;

// v1160: zero-length sample fades stay reachable on the waveform.
#[path = "v1160_zero_fade_tests.rs"] mod v1160_zero_fade_pins;
#[path = "v1161_sample_grip_hover_tests.rs"] mod v1161_sample_grip_hover_pins;
#[path = "v1164_sample_duration_tests.rs"] mod v1164_sample_duration_pins;
// v3270: the sample bend curve dropdown has a search box.
#[path = "v3270_bend_curve_search_tests.rs"] mod v3270_bend_curve_search_pins;
#[path = "v1162_stretch_pending_tests.rs"] mod v1162_stretch_pending_pins;
#[path = "v1165_clip_property_units_tests.rs"] mod v1165_clip_property_units_pins;
#[path = "v1166_envelope_curve_tests.rs"] mod v1166_envelope_curve_pins;
// v3260: that dropdown has a search box.
#[path = "v3260_env_curve_search_tests.rs"] mod v3260_env_curve_search_pins;
#[path = "v1176_master_anchor_tests.rs"] mod v1176_master_anchor_pins;
#[path = "v1175_ui1_comment_tests.rs"] mod v1175_ui1_comment_pins;
#[path = "v1177_ui3_comments_tests.rs"] mod v1177_ui3_comments_pins;
#[path = "v1178_track_step_tests.rs"] mod v1178_track_step_pins;
#[path = "v1179_click_timing_tests.rs"] mod v1179_click_timing_pins;
#[path = "v1184_preview_pcm_tests.rs"] mod v1184_preview_pcm_pins;
#[path = "v1186_rack_dir_tests.rs"] mod v1186_rack_dir_pins;
#[path = "v1182_output_ports_tests.rs"] mod v1182_output_ports_pins;
#[path = "v1185_midi_continuous_tests.rs"] mod v1185_midi_continuous_pins;
#[path = "v1183_rack_refresh_tests.rs"] mod v1183_rack_refresh_pins;
#[path = "v1181_arrangement_dock_budget_tests.rs"] mod v1181_arrangement_dock_budget_pins;
#[path = "v1187_drum_commit_tests.rs"] mod v1187_drum_commit_pins;
#[path = "v1190_grid_wheel_tests.rs"] mod v1190_grid_wheel_pins;
#[path = "v1189_route_hover_tests.rs"] mod v1189_route_hover_pins;
#[path = "v1192_reserved_f9_tests.rs"] mod v1192_reserved_f9_pins;
#[path = "v1188_tempo_hover_tests.rs"] mod v1188_tempo_hover_pins;
#[path = "v1193_clip_drag_tests.rs"] mod v1193_clip_drag_pins;
#[path = "v1202_mixer_galley_tests.rs"] mod v1202_mixer_galley_pins;
#[path = "v1203_roll_pitch_landing_tests.rs"] mod v1203_roll_pitch_landing_pins;
// v3250: the snap dropdown of the roll has a search box.
#[path = "v3250_roll_snap_search_tests.rs"] mod v3250_roll_snap_search_pins;
// v3900: so has the one of the grid toolbar.
#[path = "v3900_arranger_snap_search_tests.rs"] mod v3900_arranger_snap_search_pins;
// v4080: and its loop mode dropdown.
#[path = "v4080_loop_mode_search_tests.rs"] mod v4080_loop_mode_search_pins;
// v4120: and its quantize dropdown.
#[path = "v4120_quantize_sub_search_tests.rs"] mod v4120_quantize_sub_search_pins;
#[path = "v1195_docking_source_tests.rs"] mod v1195_docking_source_pins;
#[path = "v1205_frame_text_tests.rs"] mod v1205_frame_text_pins;
#[path = "v1204_roll_marker_meter_tests.rs"] mod v1204_roll_marker_meter_pins;
// v3240: the roll's preview list has a search box.
#[path = "v3240_roll_route_search_tests.rs"] mod v3240_roll_route_search_pins;
#[path = "v1197_hosted_preset_tests.rs"] mod v1197_hosted_preset_pins;
#[path = "v1206_sample_ruler_tests.rs"] mod v1206_sample_ruler_pins;
#[path = "v1196_live_take_tests.rs"] mod v1196_live_take_pins;
#[path = "v1209_galley_probe_tests.rs"] mod v1209_galley_probe_pins;
#[path = "v1211_header_envelope_copy_tests.rs"] mod v1211_header_envelope_copy_pins;
#[path = "v1212_native_fx_visualizer_tests.rs"] mod v1212_native_fx_visualizer_pins;
#[path = "v1230_phaser_response_tests.rs"] mod v1230_phaser_response_pins;
#[path = "v1216_follow_playhead_tests.rs"] mod v1216_follow_playhead_pins;
#[path = "v1228_vfilter_response_tests.rs"] mod v1228_vfilter_response_pins;
#[path = "v1218_compressor_history_tests.rs"] mod v1218_compressor_history_pins;
#[path = "v1239_crush_scope_tests.rs"] mod v1239_crush_scope_pins;
#[path = "v1219_instrument_output_tests.rs"] mod v1219_instrument_output_pins;
#[path = "v1279_drum_output_tests.rs"] mod v1279_drum_output_pins;
// v4100: the track dropdown of the drum machine has a search box.
#[path = "v4100_drum_track_search_tests.rs"] mod v4100_drum_track_search_pins;
#[path = "v1284_fm_routing_tests.rs"] mod v1284_fm_routing_pins;
#[path = "v1302_additive_partials_tests.rs"] mod v1302_additive_partials_pins;
#[path = "v1303_grain_window_tests.rs"] mod v1303_grain_window_pins;
#[path = "v2080_granular_start_tests.rs"] mod v2080_granular_start_pins;
#[path = "v2250_granular_ranges_tests.rs"] mod v2250_granular_ranges_pins;
#[path = "v2360_granular_drag_tests.rs"] mod v2360_granular_drag_pins;
// v2570: removing a rack asset keeps every synth on the sample it had.
#[path = "v2570_remove_picked_sample_tests.rs"] mod v2570_remove_picked_sample_pins;
// v2790: a removed sample leaves the key maps and drum pads that used it.
#[path = "v2790_remove_mapped_sample_tests.rs"] mod v2790_remove_mapped_sample_pins;
#[path = "v1304_tri_mix_tests.rs"] mod v1304_tri_mix_pins;
#[path = "v1220_transient_history_tests.rs"] mod v1220_transient_history_pins;
#[path = "v1221_gater_visualizer_tests.rs"] mod v1221_gater_visualizer_pins;
#[path = "v920_sub_custom_tests.rs"] mod v920_sub_custom_pins;
#[path = "v1224_delay_echo_tests.rs"] mod v1224_delay_echo_pins;
#[path = "v1233_topbar_status_tests.rs"] mod v1233_topbar_status_pins;
#[path = "v1247_spread_field_tests.rs"] mod v1247_spread_field_pins;
#[path = "v1223_multiband_meter_tests.rs"] mod v1223_multiband_meter_pins;
#[path = "v1225_limiter_history_tests.rs"] mod v1225_limiter_history_pins;
#[path = "v1226_convolver_visualizer_tests.rs"] mod v1226_convolver_visualizer_pins;
#[path = "v1237_dock_corner_tests.rs"] mod v1237_dock_corner_pins;
#[path = "v1234_native_fx_sidechain_tests.rs"] mod v1234_native_fx_sidechain_pins;
#[path = "v1227_flanger_comb_tests.rs"] mod v1227_flanger_comb_pins;
#[path = "v1231_enhancer_spectrum_tests.rs"] mod v1231_enhancer_spectrum_pins;
#[path = "v1232_overdrive_transfer_tests.rs"] mod v1232_overdrive_transfer_pins;
#[path = "v1240_shifter_spectrum_tests.rs"] mod v1240_shifter_spectrum_pins;
#[path = "v1242_header_corner_tests.rs"] mod v1242_header_corner_pins;
#[path = "v1245_autopan_position_tests.rs"] mod v1245_autopan_position_pins;
#[path = "v1246_waveshaper_signal_tests.rs"] mod v1246_waveshaper_signal_pins;
#[path = "v1243_vocoder_envelope_tests.rs"] mod v1243_vocoder_envelope_pins;
#[path = "v1248_native_instrument_scroll_tests.rs"] mod v1248_native_instrument_scroll_pins;
#[path = "v1255_topbar_windows_menu_tests.rs"] mod v1255_topbar_windows_menu_pins;
#[path = "v1321_midi_take_selection_tests.rs"] mod v1321_midi_take_selection_pins;
#[path = "v1306_monitor_selection_tests.rs"] mod v1306_monitor_selection_pins;
#[path = "v1276_sc_scope_tests.rs"] mod v1276_sc_scope_pins;
// v3320: the chooser a patch cable opens has a search box.
#[path = "v3320_cable_choice_search_tests.rs"] mod v3320_cable_choice_search_pins;
#[path = "v1280_drum_hits_tests.rs"] mod v1280_drum_hits_pins;
#[path = "v1315_rack_write_echo_tests.rs"] mod v1315_rack_write_echo_pins;
#[path = "v1305_multi_record_tests.rs"] mod v1305_multi_record_pins;
#[path = "v1370_rack_search_tests.rs"] mod v1370_rack_search_pins;
#[path = "v1570_vst3_suite_tests.rs"] mod v1570_vst3_suite_pins;
#[path = "v1390_rack_filter_tests.rs"] mod v1390_rack_filter_pins;
#[path = "v1312_multi_auto_rec_tests.rs"] mod v1312_multi_auto_rec_pins;
// v3230: the target dropdown of the automation manager has a search box.
#[path = "v3230_auto_target_search_tests.rs"] mod v3230_auto_target_search_pins;
// v3740: so has the one of the MIDI bindings window.
#[path = "v3740_bind_target_search_tests.rs"] mod v3740_bind_target_search_pins;
#[path = "v1350_bar1_marker_tests.rs"] mod v1350_bar1_marker_pins;
#[path = "v1340_timepos_tests.rs"] mod v1340_timepos_pins;
#[path = "v1990_playhead_start_tests.rs"] mod v1990_playhead_start_pins;
#[path = "v1380_bar1_den_tests.rs"] mod v1380_bar1_den_pins;

// v1590: a save takes the current patch of every open VST3 window.
#[path = "v1590_save_open_editor_tests.rs"] mod v1590_save_open_editor_pins;

// v1500: the master spectrum readout holds while the left button is down.
#[path = "v1500_spectrum_hold_tests.rs"] mod v1500_spectrum_hold_pins;

// v2030: key bindings with Ctrl/Cmd and Shift.
#[path = "v2030_key_combo_tests.rs"] mod v2030_key_combo_pins;

// v1700: poly mode removed; old projects still open.
#[path = "v1700_no_poly_mode_tests.rs"] mod v1700_no_poly_mode_pins;

// v1720: the top bar has no record-group button.
#[path = "v1720_no_rec_group_button_tests.rs"] mod v1720_no_rec_group_button_pins;

// v1740: the track head menu has no record-group entries.
#[path = "v1740_no_rec_group_menu_tests.rs"] mod v1740_no_rec_group_menu_pins;
// v3340: an Escape that closes a dropdown or menu does only that.
#[path = "v3340_escape_popup_tests.rs"] mod v3340_escape_popup_pins;

// v1680: two hovers that described retired playback behaviour.
#[path = "v1680_stale_tooltip_tests.rs"] mod v1680_stale_tooltip_pins;

// v2020: named effect settings are a dropdown in the script canvas.
#[path = "v2020_fx_picker_tests.rs"] mod v2020_fx_picker_pins;
#[path = "v2060_change_log_tests.rs"] mod v2060_change_log_pins;

// v2110: the other effect settings with a few choices are dropdowns too.
#[path = "v2110_fx_choice_pickers_tests.rs"] mod v2110_fx_choice_pickers_pins;
// v3140: that dropdown has a search box, in every window that draws it.
#[path = "v3140_param_choice_search_tests.rs"] mod v3140_param_choice_search_pins;
// v2130: the convolver lists its impulse files by name.
#[path = "v2130_convolver_picker_tests.rs"] mod v2130_convolver_picker_pins;
// v2170: adding, removing, moving and muting an effect slot undoes.
#[path = "v2170_chain_undo_tests.rs"] mod v2170_chain_undo_pins;
// v2180: parameter changes on built-in effects and instruments undo.
#[path = "v2180_param_undo_tests.rs"] mod v2180_param_undo_pins;
#[path = "v2200_mixer_undo_tests.rs"] mod v2200_mixer_undo_pins;
#[path = "v2420_preset_undo_tests.rs"] mod v2420_preset_undo_pins;
// v2430: choosing, swapping and removing a track's instrument undoes.
#[path = "v2430_instrument_undo_tests.rs"] mod v2430_instrument_undo_pins;
// v2460: the ninth slot of a chain plays and opens like the eighth.
#[path = "v2460_ninth_slot_tests.rs"] mod v2460_ninth_slot_pins;
// v2520: editors of built-in effects stay open side by side.
#[path = "v2520_many_fx_editors_tests.rs"] mod v2520_many_fx_editors_pins;
// v3170: the preset dropdown of those editors has a search box.
#[path = "v3170_fx_preset_search_tests.rs"] mod v3170_fx_preset_search_pins;
// v2630: windows of built-in synths stay open side by side.
#[path = "v2630_many_synth_windows_tests.rs"] mod v2630_many_synth_windows_pins;
// v2710: every synth window plots the output of its own track.
#[path = "v2710_synth_plots_tests.rs"] mod v2710_synth_plots_pins;
// v2660: sampler windows do not share their editing state.
#[path = "v2660_sampler_state_tests.rs"] mod v2660_sampler_state_pins;
// v2670: PARAMETERS windows of hosted plugins stay open side by side.
#[path = "v2670_many_params_windows_tests.rs"] mod v2670_many_params_windows_pins;
// v3180: their program, bend range and preset dropdowns have a search box.
#[path = "v3180_preset_picker_search_tests.rs"] mod v3180_preset_picker_search_pins;
// v2620: they stay open through chain edits.
#[path = "v2620_editors_survive_tests.rs"] mod v2620_editors_survive_pins;
// v2500: windows of hosted plugins stay open side by side.
#[path = "v2500_hosted_editors_tests.rs"] mod v2500_hosted_editors_pins;
// v3410: a docked plugin editor gets a frame of the plugin's size.
#[path = "v3410_embed_live_size_tests.rs"] mod v3410_embed_live_size_pins;
// v2120: a project with missing asset files still saves.
#[path = "v2120_missing_sample_tests.rs"] mod v2120_missing_sample_pins;
// v3190: the load dropdown of every preset bar has a search box.
#[path = "v3190_preset_load_search_tests.rs"] mod v3190_preset_load_search_pins;
// v3710: the sound dropdown of a drum kit pad has a search box.
#[path = "v3710_kit_pad_search_tests.rs"] mod v3710_kit_pad_search_pins;
// v2440: loading a track template undoes in one step.
#[path = "v2440_template_undo_tests.rs"] mod v2440_template_undo_pins;
// v2450: tempo and time signature edits undo.
#[path = "v2450_tempo_undo_tests.rs"] mod v2450_tempo_undo_pins;
// v2270: parameter changes on hosted plugins undo.
#[path = "v2270_hosted_undo_tests.rs"] mod v2270_hosted_undo_pins;
#[cfg(unix)]
#[path = "v2270_real_editor_tests.rs"] mod v2270_real_editor_pins;
// v2480: an export does not depend on the playhead.
#[path = "v2480_export_playhead_tests.rs"] mod v2480_export_playhead_pins;
// v3280: the sample loop seam curve dropdown has a search box.
#[path = "v3280_loop_seam_search_tests.rs"] mod v3280_loop_seam_search_pins;
// v3730: the curve dropdown of the sampler key map has a search box.
#[path = "v3730_smap_curve_search_tests.rs"] mod v3730_smap_curve_search_pins;
#[path = "v3850_sampler_asset_search_tests.rs"] mod v3850_sampler_asset_search_pins;
// v3090: a stretched curve is heard over its new length.
#[path = "v3090_auto_stretch_tests.rs"] mod v3090_auto_stretch_pins;
// v2510: volume, gain, pan, mute and master curves in an export.
#[path = "v2510_export_mixer_curves_tests.rs"] mod v2510_export_mixer_curves_pins;
// v2540: instrument and effect parameter curves in an export.
#[path = "v2540_export_plugin_curves_tests.rs"] mod v2540_export_plugin_curves_pins;
// v2550: tempo curves in an export.
#[path = "v2550_export_tempo_curve_tests.rs"] mod v2550_export_tempo_curve_pins;
// v2340: the grid stays still under a held press.
#[path = "v2340_drag_keeps_track_tests.rs"] mod v2340_drag_keeps_track_pins;
// v3430: a track can be dragged down to one pixel.
#[path = "v3430_track_min_tests.rs"] mod v3430_track_min_pins;
// v3060: which overlaps crossfade, through paste, drag, trim, undo and reload.
#[path = "v3060_paired_fades_tests.rs"] mod v3060_paired_fades_pins;
// v3490: SETTINGS is a dockable window, not a sidebar.
#[path = "v3490_settings_window_tests.rs"] mod v3490_settings_window_pins;
// v2610: a dragged clip stays under the grab point.
#[path = "v2610_drag_grab_point_tests.rs"] mod v2610_drag_grab_point_pins;
// v3460: an edited automation curve is saved in the project.
#[path = "v3460_auto_project_save_tests.rs"] mod v3460_auto_project_save_pins;
// v3500: dragging an automation clip's right edge makes its curve longer.
#[path = "v3500_auto_edge_tests.rs"] mod v3500_auto_edge_pins;
// v2950: a curve extended by a bar is edited and heard there.
#[path = "v2950_auto_extend_tests.rs"] mod v2950_auto_extend_pins;
// v3210: the snap dropdown of the automation dock has a search box.
#[path = "v3210_auto_snap_search_tests.rs"] mod v3210_auto_snap_search_pins;
// v3200: the editor's length unit dropdown has a search box.
#[path = "v3200_auto_len_search_tests.rs"] mod v3200_auto_len_search_pins;

// v3020: the global auto-crossfade preferences persist.
#[path = "v3020_auto_xf_tests.rs"] mod v3020_auto_xf_pins;
// v2100: named synth settings are a dropdown in the instrument window.
#[path = "v2100_synth_picker_tests.rs"] mod v2100_synth_picker_pins;

// v2960: a clip's time stretch is saved, copied and per placement.
#[path = "v2960_clip_stretch_tests.rs"] mod v2960_clip_stretch_pins;
// v3710: Alt-drag on a clip edge stretches the clip.
#[path = "v3710_alt_stretch_tests.rs"] mod v3710_alt_stretch_pins;
// v2940: a track's read-only flag is saved and travels with the track.
#[path = "v2940_read_only_track_tests.rs"] mod v2940_read_only_track_pins;

// v3290: overlaps crossfade by the global setting in playback and exports.
#[path = "v3290_auto_xfade_tests.rs"] mod v3290_auto_xfade_pins;
// v3600: the automatic crossfades are drawn on the clips.
#[path = "v3600_show_fades_tests.rs"] mod v3600_show_fades_pins;
// v3370: the top bar folds its time controls by measured space.
#[path = "v3370_topbar_fold_tests.rs"] mod v3370_topbar_fold_pins;
// v3450: default text sizes.
#[path = "v3450_default_text_size_tests.rs"] mod v3450_default_text_size_pins;
// v3470: the selected audio clip plays alone from the playhead.
#[path = "v3470_clip_audition_tests.rs"] mod v3470_clip_audition_pins;
// v3580: "run script file" asks, then runs a script through the frame loop.
#[path = "v3580_script_action_tests.rs"] mod v3580_script_action_pins;
// v3600: scripts added as actions, by name and key across a restart.
#[path = "v3600_user_scripts_tests.rs"] mod v3600_user_scripts_pins;
// v3680: the global crossfade switch and curve in Settings.
#[path = "v3680_auto_xf_settings_tests.rs"] mod v3680_auto_xf_settings_pins;
// v3930: the dark / light dropdown in Settings has a search box.
#[path = "v3930_theme_variant_search_tests.rs"] mod v3930_theme_variant_search_pins;
// v4130: and so has the ui theme dropdown beside it.
#[path = "v4130_ui_theme_search_tests.rs"] mod v4130_ui_theme_search_pins;
// v3610: scripts are added, previewed, run and removed from the palette.
#[path = "v3610_palette_scripts_tests.rs"] mod v3610_palette_scripts_pins;

// v3510: a carried window docks only when released on a visible target.
#[path = "v3510_dock_drop_tests.rs"] mod v3510_dock_drop_pins;
// v3540: the automatic track height fits the mixer strip.
#[path = "v3540_track_height_tests.rs"] mod v3540_track_height_pins;
// v3720: Alt+wheel zooms the track heights.
#[path = "v3720_track_zoom_tests.rs"] mod v3720_track_zoom_pins;

// v3630: the search key filters the synth picker while it is in use.
#[path = "v3630_synth_find_tests.rs"] mod v3630_synth_find_pins;
// v3690: the same key finds effects to add in an FX chain window.
#[path = "v3690_effect_find_tests.rs"] mod v3690_effect_find_pins;
// v3890: the "+ effect" dropdown of that window has a search box.
#[path = "v3890_effect_combo_search_tests.rs"] mod v3890_effect_combo_search_pins;
// v4070: so has the "+ VST plugin" dropdown.
#[path = "v4070_plugin_combo_search_tests.rs"] mod v4070_plugin_combo_search_pins;
// v3570: each row of the roll's preview list opens the synth picker for itself.
#[path = "v3570_roll_entry_synth_tests.rs"] mod v3570_roll_entry_synth_pins;

// v3880: the sampler map layer list has the shared search box.
#[path = "v3880_smap_layer_search_tests.rs"] mod v3880_smap_layer_search_pins;
// v3960: the automation value picker can leave the main window.
#[path = "v3960_auto_pick_outside_tests.rs"] mod v3960_auto_pick_outside_pins;
// v3980: so can the "Load project" chooser.
#[path = "v3980_load_opts_outside_tests.rs"] mod v3980_load_opts_outside_pins;
// v4000: and the right-click value menu.
#[path = "v4000_value_menu_outside_tests.rs"] mod v4000_value_menu_outside_pins;

// v4010: the right-click window menu can leave the main window.
#[path = "v4010_window_menu_outside_tests.rs"] mod v4010_window_menu_outside_pins;

// v4020: the command palette can leave the main window.
#[path = "v4020_palette_outside_tests.rs"] mod v4020_palette_outside_pins;

// v4030: the export window can leave the main window.
#[path = "v4030_export_outside_tests.rs"] mod v4030_export_outside_pins;

// v4050: the project save dialog can leave the main window.
#[path = "v4050_save_prompt_outside_tests.rs"] mod v4050_save_prompt_outside_pins;

// v3560: only a deliberate title-bar drag moves or docks a window.
#[path = "v3560_accidental_move_tests.rs"] mod v3560_accidental_move_pins;

#[path = "v3780_native_panel_tests.rs"] mod v3780_native_panel_pins;

// v4040: the knob wizard can leave the main window.
#[path = "v4040_knob_learn_outside_tests.rs"] mod v4040_knob_learn_outside_pins;
// v4060: the track template window can leave the main window.
#[path = "v4060_track_templates_outside_tests.rs"] mod v4060_track_templates_outside_pins;

// v3640: the drum step grid.
#[path = "v3640_drum_grid_tests.rs"] mod v3640_drum_grid_pins;

// v3750: drum steps are painted and erased with a drag, one undo each.
#[path = "v3750_drum_paint_tests.rs"] mod v3750_drum_paint_pins;

#[path = "v3820_native_sample_tests.rs"] mod v3820_native_sample_pins;
// v3940: each row of the drum grid controls its own pad.
#[path = "v3940_drum_channel_tests.rs"] mod v3940_drum_channel_pins;
// v4090: and plays it, lit while it sounds.
#[path = "v4090_pad_preview_tests.rs"] mod v4090_pad_preview_pins;

#[path = "v3870_drum_audition_tests.rs"] mod v3870_drum_audition_pins;
#[path = "v3920_dynamic_host_tests.rs"] mod v3920_dynamic_host_pins;
#[path = "v3950_external_restore_tests.rs"] mod v3950_external_restore_pins;
