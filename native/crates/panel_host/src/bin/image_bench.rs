//! Headless binary image-channel stress benchmark (macOS CGL / Windows WGL).
//! Measures upload cost, per-frame allocations, GL upload time, and polychrome sprite-atlas churn
//! for native views painting many game-drawn previews via `panel_host::native_view::put_image`.
//!
//! Usage: image_bench [--count N] [--size PX] [--rolling-frames N] [--batch-size K] [--full-frames N] [--large-frames N]

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn main() {
    eprintln!("image_bench requires macOS (CGL) or Windows (WGL) headless GL support");
    std::process::exit(1);
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn main() -> anyhow::Result<()> {
    use gpui::{App, AppContext as _, Context, IntoElement, ParentElement, Render, Styled, Window, div, img, px, size};
    use gpui_embedded::AtlasStats;
    use panel_host::{
        alloc_stats,
        headless::Headless,
        host::Host,
        native_view::{self, NativeView, ViewCtx},
    };
    use serde_json::Value;
    use std::time::Instant;

    panel_host::logger::init();

    let mut count: usize = 200;
    let mut thumb_px: u32 = 64;
    let mut rolling_frames: usize = 100;
    let mut batch_size: usize = 20;
    let mut full_frames: usize = 30;
    let mut large_count: usize = 4;
    let mut large_px: u32 = 256;
    let mut large_frames: usize = 60;

    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--count" => { i += 1; count = args[i].parse()?; }
            "--size" => { i += 1; thumb_px = args[i].parse()?; }
            "--rolling-frames" => { i += 1; rolling_frames = args[i].parse()?; }
            "--batch-size" => { i += 1; batch_size = args[i].parse()?; }
            "--full-frames" => { i += 1; full_frames = args[i].parse()?; }
            "--large-frames" => { i += 1; large_frames = args[i].parse()?; }
            "--large-count" => { i += 1; large_count = args[i].parse()?; }
            "--large-size" => { i += 1; large_px = args[i].parse()?; }
            other => anyhow::bail!("unknown argument: {other}"),
        }
        i += 1;
    }

    struct ThumbGrid {
        prefix: String,
        count: usize,
        tile_px: f32,
    }

    impl Render for ThumbGrid {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let mut row = div().size_full().flex().flex_row().flex_wrap().gap(px(2.));
            for idx in 0..self.count {
                let key = format!("{}:{idx}", self.prefix);
                if let Some(im) = native_view::image(&key) {
                    row = row.child(img(im).size(px(self.tile_px)));
                }
            }
            row
        }
    }

    fn thumb_grid(_ctx: &ViewCtx, props: &Value, _window: &mut Window, cx: &mut App) -> NativeView {
        let prefix = props.get("prefix").and_then(Value::as_str).unwrap_or("thumb").to_string();
        let count = props.get("count").and_then(Value::as_u64).unwrap_or(0) as usize;
        let tile_px = props.get("tilePx").and_then(Value::as_f64).unwrap_or(32.0) as f32;
        let view = cx.new(|_| ThumbGrid { prefix, count, tile_px });
        let v = view.clone();
        NativeView::new(view).on_props(move |props, _, cx| {
            v.update(cx, |g, cx| {
                if let Some(p) = props.get("prefix").and_then(Value::as_str) {
                    g.prefix = p.to_string();
                }
                if let Some(c) = props.get("count").and_then(Value::as_u64) {
                    g.count = c as usize;
                }
                if let Some(t) = props.get("tilePx").and_then(Value::as_f64) {
                    g.tile_px = t as f32;
                }
                cx.notify();
            });
        })
    }

    native_view::register_view("bench.thumbs", thumb_grid);

    let (w, h, scale) = (1280.0f32, 720.0f32, 1.0f32);
    let gl = Headless::new(w as i32, h as i32)?;
    println!("gl: {}", gl.gl_info());
    let mut host = unsafe { Host::new(&mut |s| gl.loader.load(s), size(px(w), px(h)), scale)? };

    let make_tree = |prefix: &str, n: usize, tile_px: f32| -> String {
        serde_json::json!({
            "accent": "#5b8def",
            "menus": [],
            "panels": [{
                "id": "bench:thumbs",
                "title": "Thumbnails",
                "w": 1200.0,
                "h": 680.0,
                "body": [{
                    "t": "native",
                    "id": "grid",
                    "kind": "bench.thumbs",
                    "h": 620.0,
                    "props": { "prefix": prefix, "count": n, "tilePx": tile_px }
                }]
            }]
        })
        .to_string()
    };

    let fill_solid = |buf: &mut [u8], b: u8, g: u8, r: u8| {
        for px in buf.chunks_exact_mut(4) {
            px[0] = b;
            px[1] = g;
            px[2] = r;
            px[3] = 255;
        }
    };

    let percentile = |vals: &mut [f32], q: f32| -> f32 {
        if vals.is_empty() { return 0.0; }
        vals.sort_by(|a, b| a.total_cmp(b));
        let idx = ((vals.len() - 1) as f32 * q).round() as usize;
        vals[idx.min(vals.len() - 1)]
    };

    let print_atlas_delta = |label: &str, a0: AtlasStats, a1: AtlasStats| {
        println!(
            "  atlas[{label}]: poly_tex={} tiles={} +allocs={} +rem={} +tex_created={} +tex_dropped={} +in_place={}",
            a1.poly_textures,
            a1.tiles,
            a1.allocs.saturating_sub(a0.allocs),
            a1.removes.saturating_sub(a0.removes),
            a1.textures_created.saturating_sub(a0.textures_created),
            a1.textures_dropped.saturating_sub(a0.textures_dropped),
            a1.in_place_updates.saturating_sub(a0.in_place_updates),
        );
    };

    // Dock the thumbnail panel and warm up layout/fonts before measuring.
    host.set_tree_json(&make_tree("thumb", count, 36.0))?;
    gl.clear_game();
    host.frame(w, h, scale);
    host.command_json(r#"{"op":"layout","left":[["bench:thumbs"]],"sizes":{"left":1200}}"#)?;
    gl.clear_game();
    host.frame(w, h, scale);

    let mut small_buf = vec![0u8; (thumb_px * thumb_px * 4) as usize];
    let mut large_buf = vec![0u8; (large_px * large_px * 4) as usize];

    // ---- Scenario 1: Bulk initial upload (N thumbnails @ thumb_px x thumb_px)
    let a0 = host.atlas_stats();
    let m0 = alloc_stats::snapshot();
    let t0 = Instant::now();
    for idx in 0..count {
        fill_solid(&mut small_buf, (idx * 3) as u8, 200, (idx * 7) as u8);
        native_view::put_image(format!("thumb:{idx}"), thumb_px, thumb_px, &small_buf).unwrap();
    }
    let put_ms = t0.elapsed().as_secs_f32() * 1000.0;
    let tf0 = Instant::now();
    gl.clear_game();
    host.frame(w, h, scale);
    let frame_ms = tf0.elapsed().as_secs_f32() * 1000.0;
    let gl_up_ms = host.last_render_timings().upload.as_secs_f32() * 1000.0;
    let m1 = alloc_stats::snapshot();
    let a1 = host.atlas_stats();
    println!(
        "BULK_INIT n={count} size={thumb_px}x{thumb_px} put_ms={put_ms:.2} frame_ms={frame_ms:.2} total_ms={:.2} gl_upload_ms={gl_up_ms:.2} allocs={} alloc_kb={:.1}",
        put_ms + frame_ms,
        m1.allocs.saturating_sub(m0.allocs),
        m1.bytes.saturating_sub(m0.bytes) as f64 / 1024.0,
    );
    print_atlas_delta("bulk_init", a0, a1);

    // ---- Scenario 2: Steady-state unchanged (100 frames)
    let mut steady_ms = Vec::with_capacity(100);
    let s0 = host.scenes_drawn();
    for _ in 0..100 {
        let tf = Instant::now();
        gl.clear_game();
        host.frame(w, h, scale);
        steady_ms.push(tf.elapsed().as_secs_f32() * 1000.0);
    }
    let s1 = host.scenes_drawn();
    println!(
        "STEADY frames=100 frame_p50={:.3} frame_p90={:.3} scenes_delta={}",
        percentile(&mut steady_ms, 0.50),
        percentile(&mut steady_ms, 0.90),
        s1 - s0,
    );

    // ---- Scenario 3: Rolling partial same-size replace (batch_size thumbs/frame x rolling_frames)
    let a0 = host.atlas_stats();
    let m0 = alloc_stats::snapshot();
    let mut put_times = Vec::with_capacity(rolling_frames);
    let mut frame_times = Vec::with_capacity(rolling_frames);
    let mut up_times = Vec::with_capacity(rolling_frames);
    let wall0 = Instant::now();
    for f in 0..rolling_frames {
        let tp = Instant::now();
        for k in 0..batch_size {
            let idx = (f * batch_size + k) % count;
            fill_solid(&mut small_buf, (f * 5 + k) as u8, 120, 255u8.wrapping_sub((f * 3) as u8));
            native_view::put_image(format!("thumb:{idx}"), thumb_px, thumb_px, &small_buf).unwrap();
        }
        put_times.push(tp.elapsed().as_secs_f32() * 1000.0);
        let tf = Instant::now();
        gl.clear_game();
        host.frame(w, h, scale);
        frame_times.push(tf.elapsed().as_secs_f32() * 1000.0);
        up_times.push(host.last_render_timings().upload.as_secs_f32() * 1000.0);
    }
    let wall_ms = wall0.elapsed().as_secs_f32() * 1000.0;
    let m1 = alloc_stats::snapshot();
    let a1 = host.atlas_stats();
    println!(
        "ROLLING_REPLACE frames={rolling_frames} batch={batch_size}/{count} size={thumb_px}x{thumb_px} wall_ms={wall_ms:.1} put_p50={:.3} frame_p50={:.3} gl_upload_p50={:.3} allocs_per_f={:.0} alloc_kb_per_f={:.1}",
        percentile(&mut put_times, 0.50),
        percentile(&mut frame_times, 0.50),
        percentile(&mut up_times, 0.50),
        m1.allocs.saturating_sub(m0.allocs) as f64 / rolling_frames as f64,
        m1.bytes.saturating_sub(m0.bytes) as f64 / 1024.0 / rolling_frames as f64,
    );
    print_atlas_delta("rolling_replace", a0, a1);

    // ---- Scenario 4: Full batch same-size refresh (all N thumbs/frame x full_frames)
    let a0 = host.atlas_stats();
    let m0 = alloc_stats::snapshot();
    let mut put_times = Vec::with_capacity(full_frames);
    let mut frame_times = Vec::with_capacity(full_frames);
    let mut up_times = Vec::with_capacity(full_frames);
    let wall0 = Instant::now();
    for f in 0..full_frames {
        let tp = Instant::now();
        for idx in 0..count {
            fill_solid(&mut small_buf, (f * 9) as u8, (idx * 2) as u8, 220);
            native_view::put_image(format!("thumb:{idx}"), thumb_px, thumb_px, &small_buf).unwrap();
        }
        put_times.push(tp.elapsed().as_secs_f32() * 1000.0);
        let tf = Instant::now();
        gl.clear_game();
        host.frame(w, h, scale);
        frame_times.push(tf.elapsed().as_secs_f32() * 1000.0);
        up_times.push(host.last_render_timings().upload.as_secs_f32() * 1000.0);
    }
    let wall_ms = wall0.elapsed().as_secs_f32() * 1000.0;
    let m1 = alloc_stats::snapshot();
    let a1 = host.atlas_stats();
    println!(
        "FULL_REPLACE frames={full_frames} n={count} size={thumb_px}x{thumb_px} wall_ms={wall_ms:.1} put_p50={:.3} frame_p50={:.3} gl_upload_p50={:.3} allocs_per_f={:.0} alloc_kb_per_f={:.1}",
        percentile(&mut put_times, 0.50),
        percentile(&mut frame_times, 0.50),
        percentile(&mut up_times, 0.50),
        m1.allocs.saturating_sub(m0.allocs) as f64 / full_frames as f64,
        m1.bytes.saturating_sub(m0.bytes) as f64 / 1024.0 / full_frames as f64,
    );
    print_atlas_delta("full_replace", a0, a1);

    // Clean small thumbs before large preview scenario.
    for idx in 0..count {
        native_view::remove_image(&format!("thumb:{idx}"));
    }
    host.set_tree_json(&make_tree("large", large_count, 256.0))?;
    gl.clear_game();
    host.frame(w, h, scale);

    // ---- Scenario 5: Large live previews (large_count x large_px x large_px, replaced every frame)
    for idx in 0..large_count {
        fill_solid(&mut large_buf, 0, 230, 0);
        native_view::put_image(format!("large:{idx}"), large_px, large_px, &large_buf).unwrap();
    }
    gl.clear_game();
    host.frame(w, h, scale);

    // Pixel check: locate green pixel in first large preview, replace with red on final frame, verify framebuffer updated.
    let probe = (40..300)
        .step_by(8)
        .flat_map(|y| (20..260).step_by(8).map(move |x| (x, y)))
        .find(|&(x, y)| {
            let p = gl.pixel(x, y);
            p[1] > 180 && p[0] < 60 && p[2] < 60
        });
    anyhow::ensure!(probe.is_some(), "failed to find painted green large preview pixel");
    let (px_x, px_y) = probe.unwrap();

    let a0 = host.atlas_stats();
    let m0 = alloc_stats::snapshot();
    let mut put_times = Vec::with_capacity(large_frames);
    let mut frame_times = Vec::with_capacity(large_frames);
    let mut up_times = Vec::with_capacity(large_frames);
    let wall0 = Instant::now();
    for f in 0..large_frames {
        let tp = Instant::now();
        for idx in 0..large_count {
            if f + 1 == large_frames {
                fill_solid(&mut large_buf, 0, 0, 230);
            } else {
                fill_solid(&mut large_buf, 220, (f * 4) as u8, (idx * 40) as u8);
            }
            native_view::put_image(format!("large:{idx}"), large_px, large_px, &large_buf).unwrap();
        }
        put_times.push(tp.elapsed().as_secs_f32() * 1000.0);
        let tf = Instant::now();
        gl.clear_game();
        host.frame(w, h, scale);
        frame_times.push(tf.elapsed().as_secs_f32() * 1000.0);
        up_times.push(host.last_render_timings().upload.as_secs_f32() * 1000.0);
    }
    let wall_ms = wall0.elapsed().as_secs_f32() * 1000.0;
    let m1 = alloc_stats::snapshot();
    let a1 = host.atlas_stats();
    let red_px = gl.pixel(px_x, px_y);
    anyhow::ensure!(
        red_px[0] > 180 && red_px[1] < 60 && red_px[2] < 60,
        "expected red pixel after same-size replace at ({px_x},{px_y}), got {red_px:?}"
    );
    println!(
        "LARGE_PREVIEW frames={large_frames} n={large_count} size={large_px}x{large_px} wall_ms={wall_ms:.1} put_p50={:.3} frame_p50={:.3} gl_upload_p50={:.3} allocs_per_f={:.0} alloc_kb_per_f={:.1} pixel_check=PASS",
        percentile(&mut put_times, 0.50),
        percentile(&mut frame_times, 0.50),
        percentile(&mut up_times, 0.50),
        m1.allocs.saturating_sub(m0.allocs) as f64 / large_frames as f64,
        m1.bytes.saturating_sub(m0.bytes) as f64 / 1024.0 / large_frames as f64,
    );
    print_atlas_delta("large_preview", a0, a1);

    for idx in 0..large_count {
        native_view::remove_image(&format!("large:{idx}"));
    }
    host.frame(w, h, scale);
    println!("gl_err=0x{:x}", gl.gl_error());
    host.shutdown();
    Ok(())
}
