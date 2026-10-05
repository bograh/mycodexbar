//! Renders the tray icon: two horizontal usage bars (top Codex, bottom Claude).

use mycodexbar_core::render::usage_class;

const BASE: i32 = 22;
/// ARGB of the unfilled bar track.
pub const TRACK: [u8; 4] = [0x60, 0x9e, 0x9e, 0x9e];

fn color(percent: f64) -> [u8; 4] {
    match usage_class(percent) {
        "crit" => [0xff, 0xe5, 0x39, 0x35],
        "warn" => [0xff, 0xff, 0xa0, 0x00],
        _ => [0xff, 0x4c, 0xaf, 0x50],
    }
}

/// `scale` 1 → 22×22, 2 → 44×44. Data is ARGB32 in network byte order, as SNI expects.
pub fn render(codex: Option<f64>, claude: Option<f64>, scale: i32) -> ksni::Icon {
    let size = BASE * scale;
    let mut data = vec![0u8; (size * size * 4) as usize];
    let (x0, bar_w) = (2 * scale, 18 * scale);
    for (value, y0) in [(codex, 4 * scale), (claude, 12 * scale)] {
        let filled = value.map_or(0, |p| ((bar_w as f64) * p.clamp(0.0, 100.0) / 100.0).round() as i32);
        for y in y0..y0 + 6 * scale {
            for x in x0..x0 + bar_w {
                let px = match value {
                    Some(p) if x - x0 < filled => color(p),
                    _ => TRACK,
                };
                let i = ((y * size + x) * 4) as usize;
                data[i..i + 4].copy_from_slice(&px);
            }
        }
    }
    ksni::Icon { width: size, height: size, data }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixel(icon: &ksni::Icon, x: i32, y: i32) -> [u8; 4] {
        let i = ((y * icon.width + x) * 4) as usize;
        icon.data[i..i + 4].try_into().unwrap()
    }

    #[test]
    fn size_scales() {
        let i = render(None, None, 1);
        assert_eq!((i.width, i.height, i.data.len()), (22, 22, 22 * 22 * 4));
        let i = render(None, None, 2);
        assert_eq!((i.width, i.height, i.data.len()), (44, 44, 44 * 44 * 4));
    }

    #[test]
    fn bars_fill_proportionally_with_class_colors() {
        let i = render(Some(50.0), Some(95.0), 1);
        // Codex bar: rows 4..10, x 2..20; 50% → first 9 px filled green.
        assert_eq!(pixel(&i, 2, 5), [0xff, 0x4c, 0xaf, 0x50]);
        assert_eq!(pixel(&i, 10, 5), [0xff, 0x4c, 0xaf, 0x50]);
        assert_eq!(pixel(&i, 11, 5), TRACK);
        // Claude bar: rows 12..18; 95% → red, nearly full.
        assert_eq!(pixel(&i, 18, 13), [0xff, 0xe5, 0x39, 0x35]);
        // Outside the bars stays transparent.
        assert_eq!(pixel(&i, 0, 0), [0, 0, 0, 0]);
        assert_eq!(pixel(&i, 5, 11), [0, 0, 0, 0]);
    }

    #[test]
    fn missing_provider_is_track_only() {
        let i = render(None, Some(75.0), 1);
        assert_eq!(pixel(&i, 2, 5), TRACK);
        assert_eq!(pixel(&i, 2, 13), [0xff, 0xff, 0xa0, 0x00]); // amber
    }
}
