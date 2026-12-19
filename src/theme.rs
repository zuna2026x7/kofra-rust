use crate::server::*;
use serde_json::{json, Map, Value};
use std::collections::HashMap;

// Theme handling ported from upstream packages/theme (MIT), same as Go version.

pub fn default_theme() -> Map<String, Value> {
    let v = json!({
        "colors": {
            "primary": "#B45309", "accent": "#0E7490", "background": "#FFFFFF",
            "surface": "#FAFAFA", "text": "#09090B", "muted": "#71717A"
        },
        "fonts": {"heading": "Geist", "body": "Geist", "mono": "Geist Mono"},
        "radius": 10, "density": "comfortable", "mode": "system"
    });
    v.as_object().unwrap().clone()
}

pub fn merge_theme(partial: &Map<String, Value>, base: &Map<String, Value>) -> Map<String, Value> {
    let mut out = base.clone();
    for k in ["radius", "density", "mode", "gradient", "preset"] {
        if let Some(v) = partial.get(k) {
            out.insert(k.into(), v.clone());
        }
    }
    for section in ["colors", "fonts"] {
        let mut merged = base
            .get(section)
            .and_then(|v| v.as_object())
            .cloned()
            .unwrap_or_default();
        if let Some(p) = partial.get(section).and_then(|v| v.as_object()) {
            for (k, v) in p {
                if !v.is_null() {
                    merged.insert(k.clone(), v.clone());
                }
            }
        }
        out.insert(section.into(), Value::Object(merged));
    }
    out
}

#[derive(Clone, Copy)]
struct Rgb(f64, f64, f64);

fn parse_hex(s: &str) -> Rgb {
    let s = s.strip_prefix('#').unwrap_or(s);
    let expanded;
    let s = if s.len() == 3 {
        expanded = s.chars().flat_map(|c| [c, c]).collect::<String>();
        &expanded
    } else {
        s
    };
    if s.len() != 6 {
        return Rgb(0.0, 0.0, 0.0);
    }
    match u32::from_str_radix(s, 16) {
        Ok(v) => Rgb(
            ((v >> 16) & 255) as f64,
            ((v >> 8) & 255) as f64,
            (v & 255) as f64,
        ),
        Err(_) => Rgb(0.0, 0.0, 0.0),
    }
}

impl Rgb {
    fn hex(&self) -> String {
        let clamp = |v: f64| v.round().clamp(0.0, 255.0) as i64;
        format!(
            "#{:02X}{:02X}{:02X}",
            clamp(self.0),
            clamp(self.1),
            clamp(self.2)
        )
    }
}

fn mix(a: &str, b: &str, t: f64) -> String {
    let (ca, cb) = (parse_hex(a), parse_hex(b));
    Rgb(
        ca.0 + (cb.0 - ca.0) * t,
        ca.1 + (cb.1 - ca.1) * t,
        ca.2 + (cb.2 - ca.2) * t,
    )
    .hex()
}

fn luminance(hex_color: &str) -> f64 {
    let c = parse_hex(hex_color);
    let f = |v: f64| {
        let v = v / 255.0;
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * f(c.0) + 0.7152 * f(c.1) + 0.0722 * f(c.2)
}

fn contrast_ratio(a: &str, b: &str) -> f64 {
    let (mut la, mut lb) = (luminance(a), luminance(b));
    if la < lb {
        std::mem::swap(&mut la, &mut lb);
    }
    (la + 0.05) / (lb + 0.05)
}

fn on_color(fill: &str) -> &'static str {
    if contrast_ratio("#FFFFFF", fill) >= contrast_ratio("#09090B", fill) {
        "#FFFFFF"
    } else {
        "#09090B"
    }
}

fn lift_for(color: &str, background: &str, ratio: f64) -> String {
    let mut w = 0.0;
    while w <= 1.001 {
        let c = mix(color, "#FFFFFF", w);
        if contrast_ratio(&c, background) >= ratio {
            return c;
        }
        w += 0.05;
    }
    "#FFFFFF".into()
}

fn palette(theme: &Map<String, Value>) -> HashMap<String, String> {
    let mut out = HashMap::new();
    if let Some(colors) = theme.get("colors").and_then(|v| v.as_object()) {
        for (k, v) in colors {
            if let Some(s) = v.as_str() {
                out.insert(k.clone(), s.to_string());
            }
        }
    }
    let defaults = default_theme();
    if let Some(colors) = defaults["colors"].as_object() {
        for (k, v) in colors {
            out.entry(k.clone())
                .or_insert_with(|| v.as_str().unwrap_or("").to_string());
        }
    }
    out
}

fn derive_dark(c: &HashMap<String, String>) -> HashMap<String, String> {
    let bg = "#09090B";
    HashMap::from([
        ("primary".into(), lift_for(&c["primary"], bg, 4.5)),
        ("accent".into(), lift_for(&c["accent"], bg, 4.5)),
        ("background".into(), bg.into()),
        ("surface".into(), "#111113".into()),
        ("text".into(), "#FAFAFA".into()),
        ("muted".into(), "#A1A1AA".into()),
    ])
}

fn semantic_colors(c: &HashMap<String, String>) -> Vec<(&'static str, String)> {
    let raised = if luminance(&c["background"]) < 0.1 {
        mix(&c["surface"], &c["text"], 0.05)
    } else {
        c["background"].clone()
    };
    let hover_target = if on_color(&c["primary"]) == "#FFFFFF" {
        "#000000"
    } else {
        "#FFFFFF"
    };
    vec![
        ("background", c["background"].clone()),
        ("surface", c["surface"].clone()),
        ("surface-raised", raised),
        ("surface-sunken", mix(&c["surface"], &c["text"], 0.03)),
        ("text", c["text"].clone()),
        ("muted", c["muted"].clone()),
        ("subtle", mix(&c["muted"], &c["background"], 0.3)),
        ("border", mix(&c["text"], &c["background"], 0.9)),
        ("border-strong", mix(&c["text"], &c["background"], 0.84)),
        ("primary", c["primary"].clone()),
        ("primary-hover", mix(&c["primary"], hover_target, 0.1)),
        ("on-primary", on_color(&c["primary"]).into()),
        ("primary-subtle", mix(&c["primary"], &c["background"], 0.9)),
        ("primary-subtle-text", mix(&c["primary"], &c["text"], 0.25)),
        ("accent", c["accent"].clone()),
        ("accent-subtle", mix(&c["accent"], &c["background"], 0.9)),
        ("ring", mix(&c["primary"], &c["background"], 0.45)),
    ]
}

pub fn check_theme(theme: &Map<String, Value>) -> Vec<Value> {
    let c = palette(theme);
    let pairs: [(&str, &str, &str, f64); 7] = [
        ("text on background", &c["text"], &c["background"], 4.5),
        ("text on surface", &c["text"], &c["surface"], 4.5),
        (
            "secondary text on background",
            &c["muted"],
            &c["background"],
            4.5,
        ),
        ("secondary text on surface", &c["muted"], &c["surface"], 4.5),
        (
            "button text on primary",
            on_color(&c["primary"]),
            &c["primary"],
            4.5,
        ),
        (
            "primary on background (links, focus)",
            &c["primary"],
            &c["background"],
            3.0,
        ),
        ("accent on background", &c["accent"], &c["background"], 3.0),
    ];
    let mut issues = Vec::new();
    for (name, fg, bg, req) in pairs {
        let ratio = (contrast_ratio(fg, bg) * 100.0).round() / 100.0;
        if ratio < req {
            issues.push(json!({"pair": name, "ratio": ratio, "required": req}));
        }
    }
    issues
}

pub fn theme_to_css(theme: &Map<String, Value>, scope: &str) -> String {
    let colors = palette(theme);
    let fonts = theme.get("fonts").and_then(|v| v.as_object());
    let font = |k: &str, def: &str| -> String {
        let v = fonts
            .and_then(|f| f.get(k))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(def);
        if v.chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '-')
            && !v.is_empty()
        {
            v.to_string()
        } else {
            let cleaned: String = v
                .chars()
                .filter(|c| !matches!(c, '"' | '\\' | '\r' | '\n' | '<' | '>' | ';' | '{' | '}'))
                .collect();
            format!("\"{cleaned}\"")
        }
    };
    let radius = theme.get("radius").and_then(|v| v.as_f64()).unwrap_or(10.0);
    let density = theme.get("density").and_then(|v| v.as_str()).unwrap_or("");
    let control_height = if density == "compact" { 32 } else { 36 };
    let mut common = vec![
        format!(
            "  --kofra-font-heading: {}, ui-sans-serif, system-ui, sans-serif;",
            font("heading", "Geist")
        ),
        format!(
            "  --kofra-font-body: {}, ui-sans-serif, system-ui, sans-serif;",
            font("body", "Geist")
        ),
        format!(
            "  --kofra-font-mono: {}, ui-monospace, SFMono-Regular, Menlo, monospace;",
            font("mono", "Geist Mono")
        ),
        format!("  --kofra-radius-sm: {}px;", (radius * 0.75).round() as i64),
        format!("  --kofra-radius-md: {}px;", radius as i64),
        format!("  --kofra-radius-lg: {}px;", (radius * 1.5).round() as i64),
        format!("  --kofra-control-height: {control_height}px;"),
    ];
    let gradient = theme.get("gradient").and_then(|v| v.as_object());
    if let Some(g) = gradient {
        let from = g.get("from").and_then(|v| v.as_str()).unwrap_or("");
        let via = g.get("via").and_then(|v| v.as_str()).unwrap_or("");
        let to = g.get("to").and_then(|v| v.as_str()).unwrap_or("");
        let angle = g.get("angle").and_then(|v| v.as_f64()).unwrap_or(135.0);
        let mut stops = vec![from];
        if !via.is_empty() {
            stops.push(via);
        }
        stops.push(to);
        let grad = format!(
            "linear-gradient({}deg, {})",
            fmt_num(angle),
            stops.join(", ")
        );
        let on_grad = if contrast_ratio("#09090B", from) > contrast_ratio("#FFFFFF", from) {
            "#09090B"
        } else {
            "#FFFFFF"
        };
        common.push(format!("  --kofra-gradient: {grad};"));
        common.push(format!(
            "  --kofra-gradient-hover: linear-gradient(rgb(0 0 0 / .1), rgb(0 0 0 / .1)), {grad};"
        ));
        common.push(format!("  --kofra-on-gradient: {on_grad};"));
        common.push(format!("  --kofra-hero: {grad};"));
        common.push(format!("  --kofra-on-hero: {on_grad};"));
    } else {
        common.push("  --kofra-gradient: linear-gradient(var(--kofra-color-primary), var(--kofra-color-primary));".into());
        common.push("  --kofra-gradient-hover: linear-gradient(var(--kofra-color-primary-hover), var(--kofra-color-primary-hover));".into());
        common.push("  --kofra-on-gradient: var(--kofra-color-on-primary);".into());
        common.push("  --kofra-hero: linear-gradient(135deg, color-mix(in srgb, var(--kofra-color-primary) 55%, #09090B), var(--kofra-color-primary));".into());
        common.push("  --kofra-on-hero: #FFFFFF;".into());
    }
    let vars = |c: &HashMap<String, String>| -> Vec<String> {
        semantic_colors(c)
            .iter()
            .map(|(k, v)| format!("  --kofra-color-{k}: {v};"))
            .collect()
    };
    let light = vars(&colors);
    let dark = vars(&derive_dark(&colors));
    let mode = theme.get("mode").and_then(|v| v.as_str()).unwrap_or("");
    let choice = format!(
        "\n{scope}[data-theme=\"dark\"] {{\n{}\n  color-scheme: dark;\n}}\n{scope}[data-theme=\"light\"] {{\n{}\n  color-scheme: light;\n}}\n",
        dark.join("\n"),
        light.join("\n")
    );
    if mode == "dark" {
        let mut all = dark.clone();
        all.extend(common);
        return format!(
            "{scope} {{\n{}\n  color-scheme: dark;\n}}\n{choice}",
            all.join("\n")
        );
    }
    let scheme = if mode == "system" {
        "light dark"
    } else {
        "light"
    };
    let mut all = light.clone();
    all.extend(common);
    let mut css = format!(
        "{scope} {{\n{}\n  color-scheme: {scheme};\n}}\n",
        all.join("\n")
    );
    if mode == "system" {
        let indented: Vec<String> = dark.iter().map(|l| format!("  {l}")).collect();
        css += &format!(
            "\n@media (prefers-color-scheme: dark) {{\n  {scope}:not([data-theme]) {{\n{}\n  }}\n}}\n",
            indented.join("\n")
        );
    }
    css + &choice
}

fn fmt_num(v: f64) -> String {
    if v == v.trunc() {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

pub fn theme_css(app: &App, _req: &Req) -> ApiResult<Resp> {
    let theme = match crate::store::store(app) {
        Ok(st) => st.theme,
        Err(_) => default_theme(),
    };
    Ok(Resp::bytes(
        200,
        "text/css; charset=utf-8",
        theme_to_css(&theme, ":root").into_bytes(),
    )
    .header("cache-control", "no-cache"))
}

pub fn theme_preview(_app: &App, req: &Req) -> ApiResult<Resp> {
    let body = req.json_map()?;
    let theme = merge_theme(&body, &default_theme());
    Ok(Resp::json(
        200,
        json!({"css": theme_to_css(&theme, ".preview-frame"), "issues": check_theme(&theme)}),
    ))
}

pub fn theme_presets(_app: &App, _req: &Req) -> ApiResult<Resp> {
    let solid =
        |id: &str, name: &str, note: &str, primary: &str, accent: &str, radius: Option<i64>| {
            let mut p = json!({
                "id": id, "name": name, "note": note, "kind": "solid",
                "colors": {
                    "primary": primary, "accent": accent, "background": "#FFFFFF",
                    "surface": "#FAFAFA", "text": "#09090B", "muted": "#71717A"
                },
                "gradient": null
            });
            if let Some(r) = radius {
                p["radius"] = json!(r);
            }
            p
        };
    Ok(Resp::json(
        200,
        json!({"items": [
            solid("amber", "Amber", "Kofra default", "#B45309", "#0E7490", None),
            solid("blue", "Blue", "Classic, trusted", "#0B57D0", "#0E7490", None),
            solid("indigo", "Indigo", "Modern, calm", "#4F46E5", "#0E7490", None),
            solid("teal", "Teal", "Fresh, distinct", "#0F766E", "#4F46E5", None),
            solid("green", "Green", "Natural, positive", "#15803D", "#B45309", None),
            solid("graphite", "Graphite", "Neutral, quiet", "#27272A", "#0B57D0", Some(6)),
        ]}),
    ))
}
