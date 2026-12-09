//! Headless end-to-end test of the overlay host: render, hit-test pass-through, drag, close, menu, typing.
use gpui::{AssetSource as _, px, size};
use gpui_component::{IconName, IconNamed as _};
use panel_host::{assets::Assets, headless::Headless, host::Host};

const TREE: &str = r##"{
  "accent": "#5b8def",
  "status": "J: toggle overlay · Esc: back",
  "menus": [{"id":"demo","title":"Demo","items":[
     {"id":"demo:toggle:demo:main","label":"Demo panel","checked":true},
     {"separator":true},
     {"id":"demo:about","label":"About","enabled":true},
     {"id":"demo:disabled","label":"Disabled item","enabled":false}]}],
  "panels": [{"id":"demo:main","title":"Demo panel","w":320,"h":420,"body":[
     {"t":"heading","s":"Hello from GPUI"},
     {"t":"text","s":"Rendered by gpui inside Minecraft's GL context.","dim":true},
     {"t":"row","children":[{"t":"button","id":"inc","label":"Increment","variant":"primary"},{"t":"button","id":"reset","label":"Reset"}]},
     {"t":"checkbox","id":"flag","label":"Enable feature","checked":true},
     {"t":"input","id":"name","value":"","placeholder":"Type here…"},
     {"t":"progress","value":0.42},
     {"t":"row","children":[{"t":"tag","s":"gpui"},{"t":"tag","s":"ok","kind":"success"},{"t":"tag","s":"warn","kind":"warning"}]},
     {"t":"separator"},
     {"t":"key_value","k":"Counter","v":"0"}]}]
}"##;

fn main() -> anyhow::Result<()> {
    panel_host::logger::init();
    let out = std::env::args().nth(1).unwrap_or_else(|| ".".into());
    let (w, h, scale) = (1280f32, 720f32, 2f32);
    let gl = Headless::new((w * scale) as i32, (h * scale) as i32)?;
    let mut host = unsafe { Host::new(&mut |s| gl.loader.load(s), size(px(w), px(h)), scale)? };
    host.set_tree_json(TREE)?;
    let frame = |host: &mut Host| {
        gl.clear_game();
        host.frame(w, h, scale);
        host.frame(w, h, scale);
    };
    frame(&mut host);
    gl.write_png(&format!("{out}/overlay_1_initial.png"))?;
    let dbg1 = host.debug_json();
    println!("dbg1 {dbg1}");
    // The panel's spawn position, so the clicks below follow it.
    let v: serde_json::Value = serde_json::from_str(&dbg1)?;
    let p0 = &v["positions"]["demo:main"];
    let (x0, y0) = (p0[0].as_f64().unwrap_or(64.) as f32, p0[1].as_f64().unwrap_or(58.) as f32);
    let (px0, py0) = (x0 + 300., y0 + 200.);
    for h in host.debug_hitboxes() { println!("  hitbox {h}"); }

    let mut fails = 0;
    let mut check = |name: &str, ok: bool| {
        println!("{} {name}", if ok { "PASS" } else { "FAIL" });
        if !ok {
            fails += 1;
        }
    };
    check("game area passes through", !host.wants_mouse(800., 600.));
    let book_svg = Assets.load(&IconName::BookOpen.path()).ok().flatten().is_some_and(|b| b.windows(4).any(|w| w == b"<svg"));
    check("gpui-component IconName::BookOpen SVG asset loads", book_svg);
    // The game (cleared to sky blue by clear_game) shows through where there is no UI.
    let sky = gl.pixel((800. * scale) as i32, (600. * scale) as i32);
    check(&format!("game visible behind the overlay {sky:?}"), sky[2] > 200 && sky[0] < 140);
    check("panel title captures", host.wants_mouse(120., 70.));
    check("toolbar captures", host.wants_mouse(600., 10.));

    // Drag the panel by its title bar.
    host.mouse_move(x0 + 86., y0 + 12.);
    host.mouse_button(0, true, 0);
    frame(&mut host);
    host.mouse_move(x0 + 386., y0 + 212.);
    frame(&mut host);
    host.mouse_button(0, false, 0);
    frame(&mut host);
    let dbg = host.debug_json();
    println!("dbg2 {dbg}");
    let want = format!("\"demo:main\":[{:.1},{:.1}]", px0, py0);
    check(&format!("drag moved panel by (300,200) {want}"), dbg.contains(&want));
    check("old panel spot now passes through", !host.wants_mouse(120., 70.));
    gl.write_png(&format!("{out}/overlay_2_dragged.png"))?;

    // Close button: right edge of the title bar.
    host.mouse_move(px0 + 320. - 13., py0 + 15.);
    frame(&mut host);
    host.mouse_button(0, true, 0);
    host.mouse_button(0, false, 0);
    frame(&mut host);
    let ev = host.drain_events_json().unwrap_or_default();
    println!("events after close click: {ev}");
    check("close event", ev.contains("\"kind\":\"close\",\"id\":\"demo:main\""));

    // Open the Demo menu.
    host.mouse_move(95., 15.);
    frame(&mut host);
    host.mouse_button(0, true, 0);
    host.mouse_button(0, false, 0);
    frame(&mut host);
    let dbg = host.debug_json();
    check("menu opened", dbg.contains("\"openMenu\":\"demo\""));
    gl.write_png(&format!("{out}/overlay_3_menu.png"))?;
    host.drain_events_json();

    // Widgets inside the dragged panel (offsets from its origin).
    let click = |host: &mut Host, x: f32, y: f32| {
        host.mouse_move(x, y);
        frame(host);
        host.mouse_button(0, true, 0);
        host.mouse_button(0, false, 0);
        frame(host);
    };
    click(&mut host, px0 + 44., py0 + 112.);
    let ev = host.drain_events_json().unwrap_or_default();
    println!("button events: {ev}");
    check("button click event", ev.contains("\"kind\":\"click\",\"id\":\"demo:main/inc\""));
    click(&mut host, px0 + 18., py0 + 137.);
    let ev = host.drain_events_json().unwrap_or_default();
    println!("checkbox events: {ev}");
    check("checkbox toggle event (false)", ev.contains("\"kind\":\"toggle\",\"id\":\"demo:main/flag\",\"value\":false"));
    check("keyboard not wanted before focusing input", !host.wants_keyboard());
    click(&mut host, px0 + 111., py0 + 162.);
    check("keyboard wanted after focusing input", host.wants_keyboard());
    for ch in ["h", "e", "l", "l", "o"] {
        host.text(ch);
    }
    frame(&mut host);
    host.key(259, 1, 0); // backspace
    host.key(259, 0, 0);
    frame(&mut host);
    let ev = host.drain_events_json().unwrap_or_default();
    println!("input events: {ev}");
    check("typed 'hello' then backspace -> 'hell'", ev.contains("\"value\":\"hell\"") && ev.contains("\"value\":\"hello\""));
    host.key(65, 1, 8); // cmd-a
    host.key(65, 0, 8);
    host.text("GPUI");
    frame(&mut host);
    let ev = host.drain_events_json().unwrap_or_default();
    println!("select-all events: {ev}");
    check("cmd-a + type replaces text", ev.contains("\"value\":\"GPUI\""));
    gl.write_png(&format!("{out}/overlay_4_typed.png"))?;
    host.blur();
    frame(&mut host);
    check("blur releases keyboard", !host.wants_keyboard());

    // Native view slot: the built-in sample view, plus a kind no host registers.
    let nv = |label: &str, with_modal: bool| {
        let modal = if with_modal {
            r#","modal":{"id":"m1","title":"Confirm","message":"Close?","confirm":"Yes","cancel":"Cancel"}"#
        } else {
            ""
        };
        format!(
            r##"{{"accent":"#5b8def","menus":[],"panels":[{{"id":"demo:nv","title":"Native","w":320,"h":300,"body":[
               {{"t":"native","id":"s","kind":"panel-lib.sample","h":120,"props":{{"label":"{label}"}}}},
               {{"t":"native","id":"x","kind":"nobody.registers.this","h":40}}]}}]{modal}}}"##
        )
    };
    host.set_tree_json(&nv("sample", false))?;
    frame(&mut host);
    frame(&mut host);
    let v: serde_json::Value = serde_json::from_str(&host.debug_json())?;
    let p = &v["positions"]["demo:nv"];
    let (nx, ny) = (p[0].as_f64().unwrap_or(64.) as f32, p[1].as_f64().unwrap_or(58.) as f32);
    check("native view not focused before a click", !host.native_focused());
    click(&mut host, nx + 160., ny + 100.);
    check("click focuses the native view", host.native_focused());
    host.drain_events_json();
    let up = host.key(265, 1, 0);
    host.key(265, 0, 0);
    frame(&mut host);
    let ev = host.drain_events_json().unwrap_or_default();
    println!("native events: {ev}");
    check("Up handled by the view", up);
    check("view emits count=1", ev.contains(r#""kind":"native","id":"demo:nv/s","value":{"name":"count","data":1}"#));

    // Open a library modal while the sample view is focused and selected: modal must win keys & Escape,
    // the view must lose focus while the modal is open and get it back when the modal closes.
    host.set_tree_json(&nv("sample", true))?;
    frame(&mut host);
    check("modal blurs focused native view", !host.native_focused());
    host.drain_events_json();
    host.key(265, 1, 0); // Up while modal is open must not reach the sample view
    host.key(265, 0, 0);
    frame(&mut host);
    let ev_up = host.drain_events_json().unwrap_or_default();
    check("Up while modal open does not reach native view", !ev_up.contains(r#""kind":"native""#));
    let modal_esc = host.key(256, 1, 0);
    host.key(256, 0, 0);
    frame(&mut host);
    let ev_esc = host.drain_events_json().unwrap_or_default();
    println!("modal escape events: {ev_esc}");
    check("Escape while modal open is handled by modal", modal_esc);
    check("Escape closes modal", ev_esc.contains(r#""kind":"modal","id":"m1","value":false"#));
    host.set_tree_json(&nv("sample", false))?;
    frame(&mut host);
    check("closing modal restores native view focus", host.native_focused());

    // Sample view's selection must still be set (it did not receive the Escape that closed the modal).
    let esc1 = host.key(256, 1, 0);
    host.key(256, 0, 0);
    frame(&mut host);
    let esc2 = host.key(256, 1, 0);
    host.key(256, 0, 0);
    check("first Escape clears the view's selection (handled)", esc1);
    check("second Escape is not handled (panel-lib's turn)", !esc2);
    host.set_tree_json(&nv("relabelled", false))?;
    frame(&mut host);
    check("props update keeps focus in the same view", host.native_focused());

    // Wheel & drag capture inside a native view: scroll over the view is consumed; a drag starting inside the view
    // and leaving the panel bounds keeps wants_mouse=true until release (both left and middle button).
    host.drain_events_json();
    host.mouse_move(nx + 160., ny + 100.);
    frame(&mut host);
    check("native view wants_mouse before scroll", host.wants_mouse(nx + 160., ny + 100.));
    let scrolled = host.scroll(0., 2.);
    frame(&mut host);
    let ev_scroll = host.drain_events_json().unwrap_or_default();
    check("scroll over native view is consumed", scrolled);
    check("native view received scroll event", ev_scroll.contains(r#""kind":"native","id":"demo:nv/s","value":{"name":"scroll","data":2.0}"#));
    check("game area outside panel passes through at rest", !host.wants_mouse(900., 500.));
    for (btn, name) in [(0, "left"), (2, "middle")] {
        host.mouse_move(nx + 160., ny + 100.);
        host.mouse_button(btn, true, 0);
        host.mouse_move(900., 500.);
        frame(&mut host);
        check(&format!("{name}-drag leaving native view keeps wants_mouse outside panel"), host.wants_mouse(900., 500.));
        host.mouse_button(btn, false, 0);
        frame(&mut host);
        check(&format!("{name}-drag release restores pass-through outside panel"), !host.wants_mouse(900., 500.));
    }

    // Binary image channel: put green swatch -> read pixel -> replace with red -> read pixel -> remove.
    let solid = |b: u8, g: u8, r: u8| -> Vec<u8> { [b, g, r, 255].repeat(16 * 16) };
    let nv_img = r##"{"accent":"#5b8def","menus":[],"panels":[{"id":"demo:nv","title":"Native","w":320,"h":300,"body":[
       {"t":"native","id":"s","kind":"panel-lib.sample","h":120,"props":{"label":"img","image":"test"}}]}]}"##;
    panel_host::native_view::put_image("test", 16, 16, &solid(0, 230, 0)).unwrap();
    host.set_tree_json(nv_img)?;
    frame(&mut host);
    let sx = ((nx + 160.) * scale) as i32;
    let swatch_y = ((ny + 45.) as i32..(ny + 135.) as i32)
        .map(|y| (y * scale as i32, gl.pixel(sx, y * scale as i32)))
        .find(|(_, px)| px[1] > 180 && px[0] < 60 && px[2] < 60);
    check(&format!("native image('test') paints green pixels ({swatch_y:?})"), swatch_y.is_some());
    if let Some((sy, _)) = swatch_y {
        panel_host::native_view::put_image("test", 16, 16, &solid(0, 0, 230)).unwrap();
        frame(&mut host);
        let red = gl.pixel(sx, sy);
        check(&format!("replacing image('test') updates pixels to red {red:?}"), red[0] > 180 && red[1] < 60 && red[2] < 60);
        panel_host::native_view::remove_image("test");
        frame(&mut host);
        let after = gl.pixel(sx, sy);
        check(&format!("removing image('test') clears the swatch {after:?}"), after[0] < 100);
    }

    gl.write_png(&format!("{out}/overlay_5_native.png"))?;
    host.blur();
    frame(&mut host);
    check("blur leaves the native view", !host.native_focused());

    // PanelHandle.activate(): two panels tabbed in a left dock, resize the dock by dragging its handle,
    // then activate the back tab -> it becomes active and the resized dock size is preserved.
    let two_panels = r##"{"accent":"#5b8def","menus":[],"panels":[
        {"id":"demo:a","title":"Alpha","w":260,"h":200,"body":[{"t":"text","s":"Alpha"}]},
        {"id":"demo:b","title":"Beta","w":260,"h":200,"body":[{"t":"text","s":"Beta"}]}]}"##;
    host.set_tree_json(two_panels)?;
    frame(&mut host);
    host.command_json(r#"{"op":"layout","left":[["demo:a","demo:b"]],"sizes":{"left":300}}"#)?;
    frame(&mut host);
    // Drag the left dock's resize handle (trailing edge at x=300) to x=410.
    // First move crosses gpui's drag threshold to start the resize; second moves the dock edge.
    host.mouse_move(299., 260.);
    frame(&mut host);
    host.mouse_button(0, true, 0);
    frame(&mut host);
    host.mouse_move(310., 260.);
    frame(&mut host);
    host.mouse_move(410., 260.);
    frame(&mut host);
    host.mouse_button(0, false, 0);
    frame(&mut host);
    let d_before: serde_json::Value = serde_json::from_str(&host.debug_json())?;
    let size_before = d_before["dock"]["docks"]["left"]["size"].as_f64().unwrap_or(0.);
    let active_before = d_before["dock"]["docks"]["left"]["active"][0].as_str().unwrap_or("").to_string();
    let back_tab = if active_before == "demo:a" { "demo:b" } else { "demo:a" };
    check(&format!("dock resized from 300 to {size_before:.1}"), size_before > 370.);
    host.command_json(&format!(r#"{{"op":"activate","panel":"{back_tab}"}}"#))?;
    frame(&mut host);
    let d_after: serde_json::Value = serde_json::from_str(&host.debug_json())?;
    let size_after = d_after["dock"]["docks"]["left"]["size"].as_f64().unwrap_or(0.);
    let active_after = d_after["dock"]["docks"]["left"]["active"][0].as_str().unwrap_or("").to_string();
    check(&format!("activate switched active tab from {active_before} to {active_after}"), active_after == back_tab);
    check(&format!("activate preserved resized dock size ({size_before:.1} -> {size_after:.1})"), (size_after - size_before).abs() < 0.5);

    // Floating activate raises a panel behind another floating panel.
    host.command_json(r#"{"op":"layout","float":["demo:a","demo:b"]}"#)?;
    frame(&mut host);
    host.command_json(r#"{"op":"activate","panel":"demo:a"}"#)?;
    frame(&mut host);
    let d_float: serde_json::Value = serde_json::from_str(&host.debug_json())?;
    let top_float = d_float["order"].as_array().and_then(|a| a.last()).and_then(|v| v.as_str()).unwrap_or("");
    check(&format!("activate raised floating panel demo:a (top={top_float})"), top_float == "demo:a");

    // scenes_drawn stays unchanged on pure re-presents and increments on a dirty redraw (used by OffscreenOverlay).
    host.frame(w, h, scale);
    let s0 = host.scenes_drawn();
    host.frame(w, h, scale);
    host.frame(w, h, scale);
    let s1 = host.scenes_drawn();
    check(&format!("scenes_drawn flat on unchanged frames ({s0} -> {s1})"), s1 == s0);
    let two_panels_updated = r##"{"accent":"#5b8def","menus":[],"panels":[
        {"id":"demo:a","title":"Alpha updated","w":260,"h":200,"body":[{"t":"text","s":"Alpha 2"}]},
        {"id":"demo:b","title":"Beta","w":260,"h":200,"body":[{"t":"text","s":"Beta"}]}]}"##;
    host.set_tree_json(two_panels_updated)?;
    host.frame(w, h, scale);
    let s2 = host.scenes_drawn();
    check(&format!("scenes_drawn increments on dirty frame ({s1} -> {s2})"), s2 == s1 + 1);

    println!("dbg3 {dbg}");
    host.shutdown();

    // Fresh Host: pre-first-frame layout + activate queued before the first frame must take effect on frame 0.
    let mut host2 = unsafe { Host::new(&mut |s| gl.loader.load(s), size(px(w), px(h)), scale)? };
    let preinit_tree = r##"{"accent":"#5b8def","menus":[],"panels":[
        {"id":"pre:a","title":"Pre A","w":260,"h":200,"body":[{"t":"text","s":"A"}]},
        {"id":"pre:b","title":"Pre B","w":260,"h":200,"body":[{"t":"text","s":"B"}]}]}"##;
    panel_host::jni_api::replay_preinit_into(
        &mut host2,
        Some(preinit_tree.to_string()),
        vec![
            r#"{"op":"layout","right":[["pre:a","pre:b"]],"sizes":{"right":340}}"#.into(),
            r#"{"op":"activate","panel":"pre:b"}"#.into(),
        ],
    );
    host2.frame(w, h, scale);
    let pre_dbg: serde_json::Value = serde_json::from_str(&host2.debug_json())?;
    let pre_size = pre_dbg["dock"]["docks"]["right"]["size"].as_f64().unwrap_or(0.);
    let pre_active = pre_dbg["dock"]["docks"]["right"]["active"][0].as_str().unwrap_or("").to_string();
    check(
        &format!("pre-first-frame layout + activate took effect (right size={pre_size:.1}, active={pre_active})"),
        (pre_size - 340.).abs() < 0.5 && pre_active == "pre:b",
    );
    host2.shutdown();

    println!("glError 0x{:x}", gl.gl_error());
    println!("RESULT {}", if fails == 0 { "ALL PASS" } else { "FAILURES" });
    Ok(())
}
