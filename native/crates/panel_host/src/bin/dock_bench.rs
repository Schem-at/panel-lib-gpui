//! Standalone headless docked-overlay benchmark (Windows WGL / macOS CGL, no JVM, no Minecraft).
//! Discriminates VM/OS-level slow mode from in-process JVM/game-driver interactions by running the same
//! `Host` + docked charts/text workload for N frames (default 2000) and printing median timings, cycles,
//! allocations, and CPU/memory/pointer-chasing calibrations.
//!
//! Usage: dock_bench [frames] [--warmup N] [--size WxH] [--scale S]

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn main() {
    eprintln!("dock_bench requires macOS (CGL) or Windows (WGL) headless GL support");
    std::process::exit(1);
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn main() -> anyhow::Result<()> {
    use gpui::{px, size};
    use panel_host::{
        headless::Headless,
        host::{Host, classify_dock_perf, format_dock_perf_verdict},
    };
    use std::time::Instant;

    panel_host::logger::init();

    let mut frames: usize = 2000;
    let mut warmup: usize = 30;
    let mut w: f32 = 1280.0;
    let mut h: f32 = 720.0;
    let mut scale: f32 = 1.0;

    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--frames" => {
                i += 1;
                frames = args.get(i).ok_or_else(|| anyhow::anyhow!("missing --frames value"))?.parse()?;
            }
            "--warmup" => {
                i += 1;
                warmup = args.get(i).ok_or_else(|| anyhow::anyhow!("missing --warmup value"))?.parse()?;
            }
            "--size" => {
                i += 1;
                let s = args.get(i).ok_or_else(|| anyhow::anyhow!("missing --size value"))?;
                let (sw, sh) = s.split_once('x').ok_or_else(|| anyhow::anyhow!("--size expects WxH"))?;
                w = sw.parse()?;
                h = sh.parse()?;
            }
            "--scale" => {
                i += 1;
                scale = args.get(i).ok_or_else(|| anyhow::anyhow!("missing --scale value"))?.parse()?;
            }
            v if !v.starts_with('-') => {
                frames = v.parse()?;
            }
            other => anyhow::bail!("unknown argument: {other}"),
        }
        i += 1;
    }

    let gl = Headless::new((w * scale) as i32, (h * scale) as i32)?;
    println!("gl: {}", gl.gl_info());
    let mut host = unsafe { Host::new(&mut |s| gl.loader.load(s), size(px(w), px(h)), scale)? };

    let initial_tree = make_tree(0);
    let tree_kb = initial_tree.len() as f32 / 1024.0;
    host.set_tree_json(&initial_tree)?;
    gl.clear_game();
    host.frame(w, h, scale);
    host.command_json(
        r#"{"op":"layout","left":[["dash:inspector"]],"right":[["dash:perf"]],"bottom":[["dash:console"]],"float":["demo:main"],"sizes":{"left":250,"right":320,"bottom":160}}"#,
    )?;

    for tick in 1..=warmup {
        host.set_tree_json(&make_tree(tick))?;
        gl.clear_game();
        host.frame(w, h, scale);
    }
    println!("{}", host.format_mem_diag("bench_start"));

    let mut frame_ms = Vec::with_capacity(frames);
    let mut gpui_draw_ms = Vec::with_capacity(frames);
    let mut gl_ms = Vec::with_capacity(frames);
    let mut parse_ms = Vec::with_capacity(frames);
    let mut mcycles = Vec::with_capacity(frames);
    let mut allocs = Vec::with_capacity(frames);
    let mut alloc_kb = Vec::with_capacity(frames);
    let mut pf_sum: u64 = 0;

    let wall0 = Instant::now();
    for step in 0..frames {
        let json = make_tree(warmup + 1 + step);
        let tp0 = Instant::now();
        host.set_tree_json(&json)?;
        parse_ms.push(tp0.elapsed().as_secs_f32() * 1000.0);

        gl.clear_game();
        host.frame(w, h, scale);
        let s = host.last_frame_sample();
        frame_ms.push(s.frame_ms);
        gpui_draw_ms.push(s.gpui_draw_ms);
        gl_ms.push(s.gl_ms);
        mcycles.push(s.mcycles);
        allocs.push(s.allocs as f32);
        alloc_kb.push(s.alloc_kb);
        pf_sum += s.pf as u64;
    }
    let wall_s = wall0.elapsed().as_secs_f32();
    let last = host.last_frame_sample();

    let (end_mem_line, chase) = host.run_mem_diag("bench_end");
    println!("{end_mem_line}");

    let f50 = percentile(&mut frame_ms, 0.50);
    let f90 = percentile(&mut frame_ms, 0.90);
    let f99 = percentile(&mut frame_ms, 0.99);
    let g50 = percentile(&mut gpui_draw_ms, 0.50);
    let g90 = percentile(&mut gpui_draw_ms, 0.90);
    let gl50 = percentile(&mut gl_ms, 0.50);
    let p50 = percentile(&mut parse_ms, 0.50);
    let mc50 = percentile(&mut mcycles, 0.50);
    let mc90 = percentile(&mut mcycles, 0.90);
    let al50 = percentile(&mut allocs, 0.50);
    let akb50 = percentile(&mut alloc_kb, 0.50);
    let pf_mean = pf_sum as f32 / frames.max(1) as f32;
    let gl_err = gl.gl_error();
    let verdict = classify_dock_perf(f50, chase);

    println!(
        "BENCH frames={frames} wall={wall_s:.2}s vp={w:.0}x{h:.0}@{scale} tree_kb={tree_kb:.2} frame_p50={f50:.2} frame_p90={f90:.2} frame_p99={f99:.2} gpui_draw_p50={g50:.2} gpui_draw_p90={g90:.2} gl_p50={gl50:.2} parse_p50={p50:.2} mcycles_p50={mc50:.2} mcycles_p90={mc90:.2} allocs_p50={al50:.0} alloc_kb_p50={akb50:.1} pf_mean={pf_mean:.2} chase_min_ns={:.0} chase_med_ns={:.0} verdict={} quads={} sprites={} paths={} path_tiles={} data_kb={:.1} gl_err=0x{gl_err:x}",
        chase.min_ns, chase.median_ns, verdict.tag(), last.quads, last.sprites, last.paths, last.path_tiles, last.data_kb
    );
    println!("{}", format_dock_perf_verdict(Some(f50), &format!("over {frames} frames"), chase));

    let dbg: serde_json::Value = serde_json::from_str(&host.debug_json())?;
    println!("profile_json {}", dbg["profile"]);

    host.shutdown();
    Ok(())
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn percentile(vals: &mut [f32], q: f32) -> f32 {
    if vals.is_empty() {
        return 0.0;
    }
    vals.sort_by(|a, b| a.total_cmp(b));
    let idx = ((vals.len() - 1) as f32 * q).round() as usize;
    vals[idx.min(vals.len() - 1)]
}

/// ~12 KB tree matching the in-game docked benchmark: `demo:main` floating plus docked `dash:perf` (charts,
/// gauges, donut, bar chart), text-heavy `dash:inspector`, and `dash:console`.
#[cfg(any(target_os = "macos", target_os = "windows"))]
fn make_tree(tick: usize) -> String {
    let vals_frame: Vec<f32> = (0..48).map(|i| 14.0 + ((i + tick) as f32 * 0.22).sin() * 6.5).collect();
    let vals_tick: Vec<f32> = (0..48).map(|i| 8.0 + ((i + tick) as f32 * 0.17).cos() * 3.5).collect();
    let vals_mem: Vec<f32> = (0..48).map(|i| 52.0 + ((i + tick) as f32 * 0.11).sin() * 14.0).collect();

    let dark_theme = serde_json::json!({
        "surface": "#16181d",
        "surfaceAlt": "#1e2128",
        "surfaceRaised": "#282c36",
        "text": "#e6e7ea",
        "textDim": "#8b8f98",
        "border": "#2e333e",
        "accent": "#e84e24",
        "flat": true,
        "capsLabels": true
    });

    let demo_main = serde_json::json!({
        "id": "demo:main",
        "title": "GPUI Demo",
        "w": 320.0,
        "h": 400.0,
        "body": [
            {"t": "heading", "s": "Hello from GPUI"},
            {"t": "text", "s": "Rendered by gpui over headless GL.", "dim": true},
            {"t": "row", "children": [
                {"t": "button", "id": "inc", "label": "Increment", "variant": "primary"},
                {"t": "button", "id": "reset", "label": "Reset", "variant": "danger"}
            ]},
            {"t": "key_value", "k": "Counter", "v": format!("{}", tick % 1000)},
            {"t": "progress", "value": ((tick % 100) as f32) / 100.0},
            {"t": "checkbox", "id": "player", "label": "Show player info", "checked": true},
            {"t": "key_value", "k": "Position", "v": format!("{:.1}  64.0  {:.1}", (tick as f32) * 0.1, -(tick as f32) * 0.05)},
            {"t": "key_value", "k": "FPS", "v": format!("{}", 115 + (tick % 12))},
            {"t": "input", "id": "name", "value": "", "placeholder": "Type here..."},
            {"t": "row", "children": [
                {"t": "tag", "s": "gpui"},
                {"t": "tag", "s": "bench", "kind": "success"},
                {"t": "tag", "s": "headless", "kind": "warning"}
            ]}
        ]
    });

    let dash_perf = serde_json::json!({
        "id": "dash:perf",
        "title": "Performance",
        "w": 320.0,
        "h": 460.0,
        "theme": dark_theme,
        "body": [
            {"t": "heading", "s": "Frame Timing", "level": 3},
            {"t": "line_chart", "h": 110.0, "legend": true, "unit": "ms", "series": [
                {"name": "Frame", "values": vals_frame, "fill": true},
                {"name": "Tick", "values": vals_tick, "fill": false}
            ]},
            {"t": "heading", "s": "Memory", "level": 3},
            {"t": "sparkline", "h": 30.0, "area": true, "values": vals_mem},
            {"t": "row", "children": [
                {"t": "gauge", "value": 30.0 + ((tick % 60) as f32), "min": 0.0, "max": 100.0, "size": 88.0, "label": "CPU"},
                {"t": "gauge", "value": 45.0 + ((tick % 40) as f32), "min": 0.0, "max": 100.0, "size": 88.0, "label": "GPU"},
                {"t": "donut", "size": 88.0, "legend": true, "center": "68%", "slices": [
                    {"label": "Render", "value": 44.0},
                    {"label": "World", "value": 31.0},
                    {"label": "Idle", "value": 25.0}
                ]}
            ]},
            {"t": "bar_chart", "h": 92.0, "horizontal": true, "unit": "%", "bars": [
                {"label": "Chunks", "value": 64.0},
                {"label": "Entities", "value": 48.0},
                {"label": "Particles", "value": 29.0},
                {"label": "Overlay", "value": 16.0}
            ]},
            {"t": "key_value", "k": "Sample", "v": format!("{tick}")},
            {"t": "key_value", "k": "Draw calls", "v": format!("{}", 420 + (tick % 17))}
        ]
    });

    let mut insp_rows = vec![serde_json::json!({"t": "heading", "s": "Scene Inspector", "level": 3})];
    for idx in 0..22 {
        insp_rows.push(serde_json::json!({
            "t": "key_value",
            "k": format!("Channel {idx:02}"),
            "v": format!("ok · {:.2} ms", 0.12 + (idx as f32) * 0.03)
        }));
    }
    insp_rows.push(serde_json::json!({"t": "row", "children": [
        {"t": "tag", "s": "synced", "kind": "success"},
        {"t": "button", "id": "refresh", "label": "Refresh", "variant": "primary"}
    ]}));
    let dash_inspector = serde_json::json!({
        "id": "dash:inspector",
        "title": "Inspector",
        "w": 260.0,
        "h": 460.0,
        "theme": dark_theme,
        "body": insp_rows
    });

    let mut console_rows = vec![
        serde_json::json!({"t": "heading", "s": "Activity Log", "level": 3}),
        serde_json::json!({"t": "row", "children": [
            {"t": "key_value", "k": "Nodes", "v": "128"},
            {"t": "key_value", "k": "Edges", "v": "256"},
            {"t": "progress", "value": 0.72, "label": "Pipeline"}
        ]}),
    ];
    for idx in 0..12 {
        console_rows.push(serde_json::json!({
            "t": "text",
            "s": format!("[12:00:{idx:02}] worker #{idx} completed pass (4096 verts, 128 batches)"),
            "mono": true,
            "dim": idx % 2 == 1
        }));
    }
    let dash_console = serde_json::json!({
        "id": "dash:console",
        "title": "Console",
        "w": 720.0,
        "h": 180.0,
        "theme": dark_theme,
        "body": console_rows
    });

    serde_json::json!({
        "accent": "#5b8def",
        "status": "J: toggle overlay · Esc: back",
        "menus": [
            {"id": "demo", "title": "Demo", "items": [
                {"id": "demo:toggle:demo:main", "label": "GPUI Demo", "checked": true, "enabled": true},
                {"id": "demo:reset", "label": "Reset counter", "enabled": true}
            ]},
            {"id": "dash", "title": "Dashboard", "items": [
                {"id": "dash:perf", "label": "Performance", "checked": true, "enabled": true},
                {"id": "dash:inspector", "label": "Inspector", "checked": true, "enabled": true},
                {"id": "dash:console", "label": "Console", "checked": true, "enabled": true}
            ]}
        ],
        "panels": [demo_main, dash_perf, dash_inspector, dash_console]
    })
    .to_string()
}
