//! The Kotlin <-> Rust UI protocol. Kotlin sends the whole overlay tree as JSON when it changes; Rust
//! returns widget events (keyed by "panelId/widgetId") that Kotlin drains every frame. Layout operations
//! (dock / float / presets / export-import across a hot reload) go through [Command].
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Deserialize, Clone, PartialEq, Default, Debug)]
#[serde(default)]
pub struct UiTree {
    pub menus: Vec<MenuSpec>,
    pub panels: Vec<PanelSpec>,
    pub modal: Option<ModalSpec>,
    pub accent: Option<String>,
    pub status: Option<String>,
    /// Draw a pointer at the mouse position (recordings: synthetic input does not move the OS cursor).
    pub cursor: bool,
    /// Mouse and keys go to the game (a click on the world passes through and never reaches gpui).
    pub game_focus: bool,
    /// Label at the left of the toolbar: None = "panel-lib", "" = no label. Font Awesome glyphs render as icons.
    pub brand: Option<String>,
}

/// A mod's look for its panels. Unset fields keep the defaults (see style::Palette::from_spec).
#[derive(Deserialize, Clone, PartialEq, Default, Debug)]
#[serde(default)]
pub struct ThemeSpec {
    pub accent: Option<String>,
    pub surface: Option<String>,
    pub surface_alt: Option<String>,
    pub surface_raised: Option<String>,
    pub border: Option<String>,
    pub text: Option<String>,
    pub text_dim: Option<String>,
    pub radius: Option<f32>,
    pub opacity: Option<f32>,
    /// A bundled font family for the mod's text ("Inter", "OpenMono").
    pub font: Option<String>,
    /// Weight of titles, headings and bold text (default 600).
    pub title_weight: Option<f32>,
    /// Stronger hairline: hovered outlines and emphasised rules.
    pub border_strong: Option<String>,
    /// Faintest text: axis labels, placeholders.
    pub text_faint: Option<String>,
    /// Fill of primary buttons (default: the accent) and its hover.
    pub accent_fill: Option<String>,
    pub accent_fill_hover: Option<String>,
    /// Accent used for text (default: the accent).
    pub accent_text: Option<String>,
    pub positive: Option<String>,
    pub negative: Option<String>,
    /// Chart series colours (default: the accent, then a fixed set).
    pub series: Vec<String>,
    /// Flat surfaces: no panel shadow, outlined controls whose outline darkens on hover, dashed dividers.
    pub flat: bool,
    /// Dot identity: dot-grid panel backgrounds, dot-matrix chart fills, dotted sparklines.
    pub dots: bool,
    /// Section labels as small tracked capitals with a leading accent dot.
    pub caps_labels: bool,
}

#[derive(Deserialize, Clone, PartialEq, Debug)]
pub struct MenuSpec {
    pub id: String,
    pub title: String,
    /// The mod's accent: tints the menu title.
    #[serde(default)]
    pub accent: Option<String>,
    /// The mod's theme for its dropdown.
    #[serde(default)]
    pub theme: Option<ThemeSpec>,
    #[serde(default)]
    pub items: Vec<MenuItemSpec>,
    /// The mod's toolbar actions, shown right after its menu title in this order.
    #[serde(default)]
    pub actions: Vec<ActionSpec>,
}

/// A labelled toolbar item of one mod; a click emits ("menu", id).
#[derive(Deserialize, Clone, PartialEq, Debug)]
pub struct ActionSpec {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub active: bool,
    #[serde(default)]
    pub tooltip: Option<String>,
}

#[derive(Deserialize, Clone, PartialEq, Debug)]
pub struct MenuItemSpec {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub checked: Option<bool>,
    #[serde(default)]
    pub separator: bool,
}

fn yes() -> bool {
    true
}
fn one() -> f32 {
    1.
}

#[derive(Deserialize, Clone, PartialEq, Debug)]
pub struct PanelSpec {
    pub id: String,
    pub title: String,
    #[serde(default = "default_w")]
    pub w: f32,
    #[serde(default = "default_h")]
    pub h: f32,
    /// Initial placement the first time the panel opens: "float" (default), "left", "right", "bottom".
    #[serde(default)]
    pub dock: Option<String>,
    #[serde(default)]
    pub body: Vec<Node>,
    /// The owning mod's theme; None = the default look with the global accent.
    #[serde(default)]
    pub theme: Option<ThemeSpec>,
}

fn default_w() -> f32 {
    320.
}
fn default_h() -> f32 {
    420.
}

#[derive(Deserialize, Clone, PartialEq, Debug)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum Node {
    // ---- text & decoration
    Text {
        s: String,
        #[serde(default)]
        dim: bool,
        #[serde(default)]
        bold: bool,
        #[serde(default)]
        center: bool,
        /// One line, cut with an ellipsis.
        #[serde(default)]
        truncate: bool,
        #[serde(default)]
        mono: bool,
        #[serde(default)]
        size: Option<f32>,
        #[serde(default)]
        color: Option<String>,
    },
    Heading {
        s: String,
        /// 1 = large title, 2 = section (default), 3 = small caps label.
        #[serde(default)]
        level: Option<u8>,
    },
    Tag {
        s: String,
        #[serde(default)]
        kind: Option<String>,
    },
    Badge {
        s: String,
        #[serde(default)]
        color: Option<String>,
    },
    KeyValue {
        k: String,
        v: String,
        #[serde(default)]
        color: Option<String>,
    },
    Progress {
        value: f32,
        #[serde(default)]
        color: Option<String>,
        #[serde(default)]
        label: Option<String>,
    },
    Stat {
        label: String,
        value: String,
        #[serde(default)]
        delta: Option<String>,
        #[serde(default)]
        good: Option<bool>,
        #[serde(default)]
        trend: Vec<f32>,
        #[serde(default)]
        color: Option<String>,
        /// Smaller value text and padding, for narrow tiles.
        #[serde(default)]
        compact: bool,
    },
    Separator,
    Space {
        #[serde(default = "eight")]
        h: f32,
    },
    Spacer,
    // ---- layout
    Row {
        #[serde(default)]
        children: Vec<Node>,
        #[serde(default)]
        gap: Option<f32>,
        #[serde(default)]
        justify: Option<String>,
    },
    Column {
        #[serde(default)]
        children: Vec<Node>,
        #[serde(default)]
        gap: Option<f32>,
    },
    Columns {
        #[serde(default)]
        children: Vec<Node>,
        #[serde(default)]
        gap: Option<f32>,
    },
    Grid {
        #[serde(default = "two")]
        cols: usize,
        #[serde(default)]
        children: Vec<Node>,
        #[serde(default)]
        gap: Option<f32>,
    },
    Card {
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        children: Vec<Node>,
    },
    Collapsible {
        id: String,
        title: String,
        #[serde(default = "yes")]
        open: bool,
        #[serde(default)]
        children: Vec<Node>,
    },
    Tabs {
        id: String,
        tabs: Vec<TabSpec>,
        #[serde(default)]
        active: Option<usize>,
    },
    /// [h] = max height in px; None fills the remaining height of the panel (in a column, box or tab that fills
    /// too). [bottom] emits "bottom" once each time the end comes into view (again after the content grows).
    Scroll {
        #[serde(default)]
        id: String,
        #[serde(default)]
        h: Option<f32>,
        #[serde(default)]
        bottom: bool,
        #[serde(default)]
        children: Vec<Node>,
    },
    // ---- inputs
    /// A registered gpui view (see native_view). [h] = height in px; None fills the remaining height, like a scroll.
    Native {
        id: String,
        kind: String,
        #[serde(default)]
        props: serde_json::Value,
        #[serde(default)]
        h: Option<f32>,
    },
    Button {
        id: String,
        label: String,
        #[serde(default)]
        variant: Option<String>,
        #[serde(default)]
        disabled: bool,
        #[serde(default)]
        selected: bool,
        #[serde(default)]
        tooltip: Option<String>,
        #[serde(default)]
        w: Option<f32>,
    },
    Checkbox {
        id: String,
        label: String,
        checked: bool,
        #[serde(default)]
        disabled: bool,
    },
    Switch {
        id: String,
        #[serde(default)]
        label: String,
        on: bool,
        #[serde(default)]
        disabled: bool,
    },
    Input {
        id: String,
        #[serde(default)]
        value: String,
        #[serde(default)]
        placeholder: String,
        #[serde(default)]
        multiline: bool,
        #[serde(default)]
        rows: Option<usize>,
        #[serde(default)]
        masked: bool,
        #[serde(default)]
        disabled: bool,
        #[serde(default)]
        w: Option<f32>,
        /// Take the remaining width of a row.
        #[serde(default)]
        grow: bool,
    },
    /// A GL texture from the host (same context): schematic previews, avatars, offscreen renders.
    /// Size: w+h, or w / h with [aspect] (w:h), or the full width with [aspect]. [interactive] emits
    /// "drag" ("dx,dy,button" in px while a button is held) and "wheel" (lines, + = up).
    Image {
        #[serde(default)]
        id: String,
        #[serde(default)]
        tex: u32,
        #[serde(default)]
        w: Option<f32>,
        #[serde(default)]
        h: Option<f32>,
        #[serde(default)]
        aspect: Option<f32>,
        #[serde(default)]
        flip: bool,
        #[serde(default)]
        radius: f32,
        #[serde(default)]
        interactive: bool,
        /// Ignore the texture's alpha (framebuffer targets).
        #[serde(default)]
        opaque: bool,
        /// Shown centred when tex is 0 (loading / missing).
        #[serde(default)]
        placeholder: Option<String>,
        /// "fill" (default: stretch to the box) or "cover" (keep the texture's aspect, crop the overflow).
        #[serde(default)]
        fit: Option<String>,
    },
    /// A hoverable, clickable container (cards, list rows); emits "click".
    Clickable {
        id: String,
        #[serde(default)]
        children: Vec<Node>,
        #[serde(default)]
        w: Option<f32>,
        #[serde(default)]
        selected: bool,
        #[serde(default)]
        tooltip: Option<String>,
        #[serde(default)]
        pad: Option<f32>,
        #[serde(default)]
        row: bool,
    },
    /// Generic sized container.
    #[serde(rename = "box")]
    Boxed {
        #[serde(default)]
        children: Vec<Node>,
        #[serde(default)]
        w: Option<f32>,
        #[serde(default)]
        h: Option<f32>,
        #[serde(default)]
        grow: bool,
        #[serde(default)]
        row: bool,
        #[serde(default)]
        gap: Option<f32>,
        #[serde(default)]
        pad: Option<f32>,
        #[serde(default)]
        center: bool,
        #[serde(default)]
        bg: Option<String>,
        #[serde(default)]
        border: bool,
        #[serde(default)]
        radius: Option<f32>,
    },
    /// Hover text for the wrapped children.
    Tooltip {
        s: String,
        #[serde(default)]
        children: Vec<Node>,
    },
    Slider {
        id: String,
        #[serde(default)]
        label: Option<String>,
        value: f32,
        #[serde(default)]
        min: f32,
        #[serde(default = "one")]
        max: f32,
        #[serde(default)]
        step: f32,
        #[serde(default)]
        decimals: Option<usize>,
        #[serde(default)]
        suffix: Option<String>,
        #[serde(default)]
        disabled: bool,
    },
    Radio {
        id: String,
        options: Vec<String>,
        #[serde(default)]
        selected: Option<usize>,
        #[serde(default)]
        horizontal: bool,
    },
    Select {
        id: String,
        options: Vec<String>,
        #[serde(default)]
        selected: Option<usize>,
        #[serde(default)]
        placeholder: String,
        #[serde(default)]
        disabled: bool,
    },
    Swatches {
        id: String,
        colors: Vec<String>,
        #[serde(default)]
        selected: Option<usize>,
    },
    // ---- data
    Table {
        id: String,
        columns: Vec<ColumnSpec>,
        rows: Vec<Vec<String>>,
        #[serde(default)]
        selected: Option<usize>,
        #[serde(default)]
        h: Option<f32>,
        #[serde(default = "yes")]
        sortable: bool,
    },
    Tree {
        id: String,
        nodes: Vec<TreeNode>,
        #[serde(default)]
        selected: Option<String>,
    },
    Log {
        #[serde(default)]
        id: String,
        lines: Vec<LogLine>,
        #[serde(default = "log_h")]
        h: f32,
    },
    // ---- charts
    LineChart {
        series: Vec<Series>,
        #[serde(default = "chart_h")]
        h: f32,
        #[serde(default)]
        min: Option<f32>,
        #[serde(default)]
        max: Option<f32>,
        #[serde(default)]
        unit: Option<String>,
        #[serde(default = "yes")]
        legend: bool,
    },
    BarChart {
        bars: Vec<Bar>,
        #[serde(default = "chart_h")]
        h: f32,
        #[serde(default)]
        unit: Option<String>,
        #[serde(default)]
        horizontal: bool,
    },
    Sparkline {
        values: Vec<f32>,
        #[serde(default)]
        color: Option<String>,
        #[serde(default = "spark_h")]
        h: f32,
        #[serde(default = "yes")]
        fill: bool,
    },
    Gauge {
        value: f32,
        #[serde(default)]
        min: f32,
        #[serde(default = "one")]
        max: f32,
        #[serde(default)]
        label: Option<String>,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        color: Option<String>,
        #[serde(default = "gauge_size")]
        size: f32,
    },
    Donut {
        slices: Vec<Bar>,
        #[serde(default = "gauge_size")]
        size: f32,
        #[serde(default)]
        center: Option<String>,
        #[serde(default = "yes")]
        legend: bool,
    },
    Heatmap {
        cols: usize,
        rows: usize,
        /// Row-major 0xRRGGBB cells.
        cells: Vec<u32>,
        #[serde(default = "four")]
        cell: f32,
        #[serde(default)]
        markers: Vec<Marker>,
    },
}

fn eight() -> f32 {
    8.
}
fn four() -> f32 {
    4.
}
fn two() -> usize {
    2
}
fn chart_h() -> f32 {
    120.
}
fn spark_h() -> f32 {
    28.
}
fn gauge_size() -> f32 {
    110.
}
fn log_h() -> f32 {
    180.
}

#[derive(Deserialize, Clone, PartialEq, Debug)]
pub struct TabSpec {
    pub label: String,
    #[serde(default)]
    pub children: Vec<Node>,
}

#[derive(Deserialize, Clone, PartialEq, Debug)]
pub struct Series {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub color: Option<String>,
    pub values: Vec<f32>,
    #[serde(default)]
    pub fill: bool,
}

#[derive(Deserialize, Clone, PartialEq, Debug)]
pub struct Bar {
    pub label: String,
    pub value: f32,
    #[serde(default)]
    pub color: Option<String>,
}

#[derive(Deserialize, Clone, PartialEq, Debug)]
pub struct Marker {
    pub x: f32,
    pub y: f32,
    #[serde(default)]
    pub color: Option<String>,
    /// Heading in degrees (0 = up / north, clockwise); None draws a dot.
    #[serde(default)]
    pub angle: Option<f32>,
}

#[derive(Deserialize, Clone, PartialEq, Debug)]
pub struct ColumnSpec {
    pub label: String,
    #[serde(default)]
    pub align: Option<String>,
    #[serde(default = "one")]
    pub w: f32,
}

#[derive(Deserialize, Clone, PartialEq, Debug)]
pub struct TreeNode {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub children: Vec<TreeNode>,
    #[serde(default)]
    pub badge: Option<String>,
}

#[derive(Deserialize, Clone, PartialEq, Debug)]
pub struct LogLine {
    pub s: String,
    #[serde(default)]
    pub kind: Option<String>,
}

#[derive(Deserialize, Clone, PartialEq, Debug)]
pub struct ModalSpec {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub message: String,
    #[serde(default = "confirm_label")]
    pub confirm: String,
    #[serde(default = "cancel_label")]
    pub cancel: String,
    #[serde(default)]
    pub danger: bool,
    /// The asking mod's theme (None: the default look).
    #[serde(default)]
    pub theme: Option<ThemeSpec>,
}

fn confirm_label() -> String {
    "Confirm".into()
}
fn cancel_label() -> String {
    "Cancel".into()
}

/// Layout operations from Kotlin (Native.command).
#[derive(Deserialize, Clone, Debug)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Command {
    /// Move one panel: to = "float" | "left" | "right" | "bottom".
    Dock { panel: String, to: String },
    /// Bring one panel to the front: select its tab in its dock group without resizing, or raise it if floating.
    Activate { panel: String },
    /// Replace the whole layout. Each side is a list of tab groups (stacked as a split); sizes in px.
    Layout {
        #[serde(default)]
        left: Vec<Vec<String>>,
        #[serde(default)]
        right: Vec<Vec<String>>,
        #[serde(default)]
        bottom: Vec<Vec<String>>,
        #[serde(default)]
        float: Vec<String>,
        #[serde(default)]
        sizes: HashMap<String, f32>,
    },
    /// Returns {"placements": {...}, "positions": {...}} for restoring after a hot reload.
    Export,
    /// Focus a text input ("panelId/widgetId"). Returns "ok" or "missing" (not rendered yet).
    Focus { id: String },
    /// Take keyboard focus away from any text input.
    Blur,
    /// Profiling switches: gpu = also time a glFinish after each overlay frame.
    Profile {
        #[serde(default)]
        gpu: bool,
    },
    /// Placement hints consumed the first time each panel shows up.
    Import {
        #[serde(default)]
        placements: HashMap<String, String>,
        #[serde(default)]
        positions: HashMap<String, [f32; 2]>,
    },
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct UiEvent {
    pub kind: &'static str,
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<serde_json::Value>,
}

impl UiEvent {
    pub fn new(kind: &'static str, id: impl Into<String>) -> Self {
        Self { kind, id: id.into(), value: None }
    }
    pub fn with(mut self, value: impl Into<serde_json::Value>) -> Self {
        self.value = Some(value.into());
        self
    }
}
