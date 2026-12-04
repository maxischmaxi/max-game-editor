//! Color math and text formats. Stored colors are linear, text and hsv use srgb.

/// Srgb encoding of one linear channel.
pub fn encode(linear: f32) -> f32 {
    if linear <= 0.003_130_8 {
        linear * 12.92
    } else {
        1.055 * linear.powf(1.0 / 2.4) - 0.055
    }
}

/// Linear value of one srgb encoded channel.
pub fn decode(srgb: f32) -> f32 {
    if srgb <= 0.040_45 {
        srgb / 12.92
    } else {
        ((srgb + 0.055) / 1.055).powf(2.4)
    }
}

pub fn to_srgb(rgb: [f32; 3]) -> [f32; 3] {
    rgb.map(encode)
}

pub fn to_linear(rgb: [f32; 3]) -> [f32; 3] {
    rgb.map(decode)
}

/// Hue, saturation and value, all in 0..1.
pub fn to_hsv([r, g, b]: [f32; 3]) -> [f32; 3] {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    let hue = if delta <= 0.0 {
        0.0
    } else if max == r {
        ((g - b) / delta).rem_euclid(6.0) / 6.0
    } else if max == g {
        ((b - r) / delta + 2.0) / 6.0
    } else {
        ((r - g) / delta + 4.0) / 6.0
    };
    let saturation = if max <= 0.0 { 0.0 } else { delta / max };
    [hue, saturation, max]
}

pub fn from_hsv([h, s, v]: [f32; 3]) -> [f32; 3] {
    let h = h.rem_euclid(1.0) * 6.0;
    let c = v * s;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let m = v - c;
    let [r, g, b] = match h as u32 {
        0 => [c, x, 0.0],
        1 => [x, c, 0.0],
        2 => [0.0, c, x],
        3 => [0.0, x, c],
        4 => [x, 0.0, c],
        _ => [c, 0.0, x],
    };
    [r + m, g + m, b + m]
}

/// Splits an hdr color into a color within 0..1 and the factor it was scaled by.
pub fn split_hdr(rgb: [f32; 3]) -> ([f32; 3], f32) {
    let peak = rgb[0].max(rgb[1]).max(rgb[2]);
    if peak > 1.0 {
        (rgb.map(|c| c / peak), peak)
    } else {
        (rgb, 1.0)
    }
}

fn byte(unit: f32) -> u8 {
    (unit.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// `#rrggbb`, or `#rrggbbaa` when `alpha` is given and not opaque.
pub fn hex(linear: [f32; 4], alpha: bool) -> String {
    let [r, g, b] = to_srgb([linear[0], linear[1], linear[2]]).map(byte);
    let a = byte(linear[3]);
    if alpha && a < 255 {
        format!("#{r:02X}{g:02X}{b:02X}{a:02X}")
    } else {
        format!("#{r:02X}{g:02X}{b:02X}")
    }
}

/// Css like `rgb(255, 128, 0)` or `rgba(255, 128, 0, 0.5)`.
pub fn css(linear: [f32; 4], alpha: bool) -> String {
    let [r, g, b] = to_srgb([linear[0], linear[1], linear[2]]).map(byte);
    if alpha && linear[3] < 1.0 {
        format!(
            "rgba({r}, {g}, {b}, {})",
            trim(linear[3].clamp(0.0, 1.0), 3)
        )
    } else {
        format!("rgb({r}, {g}, {b})")
    }
}

/// Linear channels as a list, the way the map files store them.
pub fn floats(linear: [f32; 4], alpha: bool) -> String {
    let count = if alpha { 4 } else { 3 };
    let parts: Vec<String> = linear[..count].iter().map(|c| trim(*c, 4)).collect();
    format!("[{}]", parts.join(", "))
}

fn trim(value: f32, decimals: usize) -> String {
    let text = format!("{value:.decimals$}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text.is_empty() || text == "-" {
        "0".into()
    } else {
        text.into()
    }
}

/// A color read from text: linear channels and the alpha, if the text had one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Parsed {
    pub rgb: [f32; 3],
    pub alpha: Option<f32>,
}

/// Reads hex (`#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`, `#` optional),
/// css `rgb(..)` / `rgba(..)`, or a list of linear floats like `[0.2, 0.5, 1.0]`.
pub fn parse(text: &str) -> Option<Parsed> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let lower = text.to_ascii_lowercase();
    if let Some(inner) = lower
        .strip_prefix("rgba(")
        .or_else(|| lower.strip_prefix("rgb("))
    {
        return parse_css(inner.strip_suffix(')')?);
    }
    if let Some(parsed) = parse_hex(&lower) {
        return Some(parsed);
    }
    parse_floats(&lower)
}

fn parse_hex(text: &str) -> Option<Parsed> {
    let digits = text.strip_prefix('#').unwrap_or(text);
    if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let values: Vec<u8> = match digits.len() {
        3 | 4 => digits
            .chars()
            .map(|c| c.to_digit(16).map(|d| d as u8 * 17))
            .collect::<Option<_>>()?,
        6 | 8 => (0..digits.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&digits[i..i + 2], 16).ok())
            .collect::<Option<_>>()?,
        _ => return None,
    };
    let unit = |v: u8| v as f32 / 255.0;
    Some(Parsed {
        rgb: to_linear([unit(values[0]), unit(values[1]), unit(values[2])]),
        alpha: values.get(3).copied().map(unit),
    })
}

fn numbers(text: &str) -> Option<Vec<f32>> {
    let numbers: Vec<f32> = text
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|part| !part.is_empty())
        .map(|part| part.parse::<f32>().ok().filter(|v| v.is_finite()))
        .collect::<Option<_>>()?;
    (3..=4).contains(&numbers.len()).then_some(numbers)
}

fn parse_css(inner: &str) -> Option<Parsed> {
    let values = numbers(inner)?;
    let unit = |v: f32| (v / 255.0).clamp(0.0, 1.0);
    Some(Parsed {
        rgb: to_linear([unit(values[0]), unit(values[1]), unit(values[2])]),
        alpha: values.get(3).map(|a| a.clamp(0.0, 1.0)),
    })
}

fn parse_floats(text: &str) -> Option<Parsed> {
    let inner = text
        .trim_start_matches(['[', '('])
        .trim_end_matches([']', ')']);
    let values = numbers(inner)?;
    if values.iter().any(|v| *v < 0.0) {
        return None;
    }
    Some(Parsed {
        rgb: [values[0], values[1], values[2]],
        alpha: values.get(3).map(|a| a.clamp(0.0, 1.0)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// For formats rounded to bytes.
    fn near(a: &[f32], b: &[f32], tolerance: f32) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < tolerance)
    }

    fn close(a: &[f32], b: &[f32]) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-3)
    }

    #[test]
    fn srgb_round_trips() {
        for i in 0..=255 {
            let srgb = i as f32 / 255.0;
            assert!((encode(decode(srgb)) - srgb).abs() < 1e-5);
        }
    }

    #[test]
    fn hsv_round_trips() {
        for rgb in [
            [1.0, 0.0, 0.0],
            [0.2, 0.6, 0.9],
            [0.5, 0.5, 0.5],
            [0.0, 0.0, 0.0],
        ] {
            assert!(close(&from_hsv(to_hsv(rgb)), &rgb), "{rgb:?}");
        }
        assert!(close(&to_hsv([0.0, 1.0, 0.0]), &[1.0 / 3.0, 1.0, 1.0]));
    }

    #[test]
    fn hex_is_srgb() {
        assert_eq!(hex([1.0, 0.0, 0.0, 1.0], true), "#FF0000");
        assert_eq!(hex([decode(0.5), 0.0, 1.0, 0.5], true), "#8000FF80");
        assert_eq!(hex([0.0, 0.0, 0.0, 0.5], false), "#000000");
    }

    #[test]
    fn hex_round_trips() {
        let color = [0.2, 0.4, 0.8, 0.6];
        let parsed = parse(&hex(color, true)).unwrap();
        assert!(near(&parsed.rgb, &color[..3], 0.01));
        assert!((parsed.alpha.unwrap() - 0.6).abs() < 0.01);
    }

    #[test]
    fn parses_hex_forms() {
        let red = Some(Parsed {
            rgb: [1.0, 0.0, 0.0],
            alpha: None,
        });
        assert_eq!(parse("#ff0000"), red);
        assert_eq!(parse("FF0000"), red);
        assert_eq!(parse(" #f00 "), red);
        assert_eq!(parse("#f008").unwrap().alpha, Some(136.0 / 255.0));
        assert_eq!(parse("#ff000080").unwrap().alpha, Some(128.0 / 255.0));
    }

    #[test]
    fn parses_css() {
        let parsed = parse("rgb(255, 0, 0)").unwrap();
        assert!(close(&parsed.rgb, &[1.0, 0.0, 0.0]));
        assert_eq!(parsed.alpha, None);
        let parsed = parse("RGBA(0 0 255 0.5)").unwrap();
        assert!(close(&parsed.rgb, &[0.0, 0.0, 1.0]));
        assert_eq!(parsed.alpha, Some(0.5));
    }

    #[test]
    fn parses_linear_floats() {
        let parsed = parse("[0.2, 0.5, 1.0, 0.25]").unwrap();
        assert_eq!(parsed.rgb, [0.2, 0.5, 1.0]);
        assert_eq!(parsed.alpha, Some(0.25));
        assert_eq!(parse("0.2 0.5 3.0").unwrap().rgb, [0.2, 0.5, 3.0]);
    }

    #[test]
    fn rejects_garbage() {
        for text in [
            "",
            "#ff000",
            "#gg0000",
            "rgb(1, 2)",
            "hello",
            "[1, 2, 3, 4, 5]",
            "-1 0 0",
        ] {
            assert_eq!(parse(text), None, "{text}");
        }
    }

    #[test]
    fn formats_round_trip_through_parse() {
        let color = [0.25, 0.5, 0.75, 0.5];
        let parsed = parse(&floats(color, true)).unwrap();
        assert!(close(&parsed.rgb, &color[..3]));
        let parsed = parse(&css(color, true)).unwrap();
        assert!(near(&parsed.rgb, &color[..3], 0.01));
        assert_eq!(parsed.alpha, Some(0.5));
    }

    #[test]
    fn splits_hdr() {
        assert_eq!(split_hdr([0.5, 0.2, 0.1]), ([0.5, 0.2, 0.1], 1.0));
        let (base, intensity) = split_hdr([4.0, 2.0, 0.0]);
        assert_eq!(base, [1.0, 0.5, 0.0]);
        assert_eq!(intensity, 4.0);
    }
}
