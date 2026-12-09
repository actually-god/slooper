// throwaway: print plugin-side text of one param at several norms
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let name = a[2].to_lowercase();
    let p = vst3_host::simple::load_plugin_with_settings(std::path::Path::new(&a[1]), 48000.0, 512).unwrap();
    let ps = p.get_parameters().unwrap();
    for q in ps.iter().filter(|q| q.name.to_lowercase() == name) {
        println!("PARAM id={} {:?} steps={} unit={:?} def={}", q.id, q.name, q.step_count, q.unit, q.default);
        for i in 0..=24 { let v = i as f64 / 24.0; println!("  {v:.4} -> {:?}", p.format_parameter(q.id, v)); }
    }
    std::mem::forget(p);
    std::process::exit(0);
}
