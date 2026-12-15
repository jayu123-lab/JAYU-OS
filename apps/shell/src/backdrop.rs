//! The frosted backdrop behind the launcher: the wallpaper, small and
//! heavily blurred, so drawing it stretched under a tint reads as glass.

use norbanner_shell::icons::IconImage;

/// A soft wash of a picture's colours (an album cover behind its music
/// widget): shrunk to a few pixels by averaging, then blurred, so nothing
/// of its shapes or letters shows, only its light.
pub fn ambient(image: &IconImage) -> IconImage {
    const SIDE: usize = 18;
    let (w, h) = (image.width as usize, image.height as usize);
    let mut small = IconImage {
        width: SIDE as u32,
        height: SIDE as u32,
        bgra: vec![0; SIDE * SIDE * 4],
    };
    if w == 0 || h == 0 || image.bgra.len() < w * h * 4 {
        return small;
    }
    for sy in 0..SIDE {
        for sx in 0..SIDE {
            let (x0, x1) = (sx * w / SIDE, ((sx + 1) * w / SIDE).max(sx * w / SIDE + 1));
            let (y0, y1) = (sy * h / SIDE, ((sy + 1) * h / SIDE).max(sy * h / SIDE + 1));
            let mut sum = [0u32; 4];
            let mut n = 0u32;
            for y in y0..y1.min(h) {
                for x in x0..x1.min(w) {
                    let p = (y * w + x) * 4;
                    for (c, item) in sum.iter_mut().enumerate() {
                        *item += u32::from(image.bgra[p + c]);
                    }
                    n += 1;
                }
            }
            let o = (sy * SIDE + sx) * 4;
            for (c, item) in sum.iter().enumerate() {
                small.bgra[o + c] = (*item / n.max(1)) as u8;
            }
        }
    }
    blur(&mut small, 3);
    small
}

/// The cover's liveliest colour, from its wash (see `ambient`): its pixels
/// averaged, the saturated and bright ones counting most, then brightened
/// so it can glow. `None` for a grey cover.
pub fn cover_color(wash: &IconImage) -> Option<norbanner_theme::Color> {
    let mut sum = [0.0f32; 3];
    let mut total = 0.0f32;
    for px in wash.bgra.as_chunks::<4>().0 {
        let (b, g, r) = (
            f32::from(px[0]) / 255.0,
            f32::from(px[1]) / 255.0,
            f32::from(px[2]) / 255.0,
        );
        let most = r.max(g).max(b);
        let least = r.min(g).min(b);
        let saturation = if most > 0.0 {
            (most - least) / most
        } else {
            0.0
        };
        let weight = saturation * saturation * most + 0.0005;
        sum[0] += r * weight;
        sum[1] += g * weight;
        sum[2] += b * weight;
        total += weight;
    }
    if total <= 0.0 {
        return None;
    }
    let (r, g, b) = (sum[0] / total, sum[1] / total, sum[2] / total);
    let most = r.max(g).max(b);
    let least = r.min(g).min(b);
    if most < 0.02 || (most - least) / most < 0.12 {
        return None;
    }
    // As bright as it goes, keeping its hue.
    let k = 1.0 / most;
    Some(norbanner_theme::Color::rgba(r * k, g * k, b * k, 1.0))
}

/// Blurs `image` in place with three box passes each way (close to a
/// Gaussian of the same radius). Edges repeat their last pixel.
pub fn blur(image: &mut IconImage, radius: usize) {
    let (w, h) = (image.width as usize, image.height as usize);
    if w == 0 || h == 0 || radius == 0 || image.bgra.len() < w * h * 4 {
        return;
    }
    let mut scratch = vec![0u8; w * h * 4];
    for _ in 0..3 {
        pass(&image.bgra, &mut scratch, w, h, radius, true);
        pass(&scratch, &mut image.bgra, w, h, radius, false);
    }
}

/// One box pass along rows (`horizontal`) or columns, `src` into `dst`.
fn pass(src: &[u8], dst: &mut [u8], w: usize, h: usize, radius: usize, horizontal: bool) {
    let (lines, len) = if horizontal { (h, w) } else { (w, h) };
    let at = |line: usize, i: usize| {
        if horizontal {
            (line * w + i) * 4
        } else {
            (i * w + line) * 4
        }
    };
    let span = (radius * 2 + 1) as u32;
    for line in 0..lines {
        let mut sum = [0u32; 4];
        // The window around index 0, edges clamped.
        for k in 0..=radius * 2 {
            let i = k.saturating_sub(radius).min(len - 1);
            let p = at(line, i);
            for c in 0..4 {
                sum[c] += u32::from(src[p + c]);
            }
        }
        for i in 0..len {
            let p = at(line, i);
            for c in 0..4 {
                dst[p + c] = ((sum[c] + span / 2) / span) as u8;
            }
            let out = at(line, i.saturating_sub(radius));
            let inn = at(line, (i + radius + 1).min(len - 1));
            for c in 0..4 {
                sum[c] = sum[c] + u32::from(src[inn + c]) - u32::from(src[out + c]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(w: u32, h: u32, f: impl Fn(u32, u32) -> u8) -> IconImage {
        let mut bgra = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let v = f(x, y);
                bgra.extend_from_slice(&[v, v, v, 255]);
            }
        }
        IconImage {
            width: w,
            height: h,
            bgra,
        }
    }

    #[test]
    fn flat_stays_flat() {
        let mut img = image(9, 7, |_, _| 120);
        blur(&mut img, 3);
        assert!(img.bgra.chunks(4).all(|p| p == [120, 120, 120, 255]));
    }

    #[test]
    fn hard_edge_softens() {
        let mut img = image(20, 4, |x, _| if x < 10 { 0 } else { 255 });
        blur(&mut img, 2);
        let at = |x: usize| img.bgra[x * 4];
        assert!(at(0) < 10 && at(19) > 245);
        assert!(at(9) > 40 && at(10) < 215);
        assert!((0..19).all(|x| at(x) <= at(x + 1)));
    }
}
