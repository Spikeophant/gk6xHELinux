//! Writes QGIF, the format of moving pictures on the IF68's screen.
//! Source: the description of the QK108's format in wyattades/keyscreen,
//! PROTOCOL.md, 2026-12-24. Written from that, without using its code.
use crate::theme::Rgb;

/// Two colors as RGB565, low byte first, then a row of 2-bit choices per byte.
type Tile = [u8; 8];
/// Tiles are this many pixels wide and high.
const SIDE: usize = 4;

fn pack([r, g, b]: Rgb) -> u16 {
    let [r, g, b] = [r, g, b].map(u16::from);
    r >> 3 << 11 | g >> 2 << 5 | b >> 3
}

fn unpack(color: u16) -> [i32; 3] {
    let [r, g, b] = [color >> 11, color >> 5 & 63, color & 31].map(i32::from);
    [r << 3 | r >> 2, g << 2 | g >> 4, b << 3 | b >> 2]
}

/// The two colors, then two mixtures of them.
fn palette(a: u16, b: u16) -> [[i32; 3]; 4] {
    let [a, b] = [a, b].map(unpack);
    let mix = |x: [i32; 3], y: [i32; 3]| std::array::from_fn(|i| (2 * x[i] + y[i] + 1) / 3);
    [a, b, mix(a, b), mix(b, a)]
}

fn distance(a: [i32; 3], b: [i32; 3]) -> i32 {
    (0..3).map(|i| (a[i] - b[i]).pow(2)).sum()
}

fn tile(pixels: [Rgb; SIDE * SIDE]) -> Tile {
    let packed = pixels.map(pack);
    let mut ends = (packed[0], packed[0]);
    let mut widest = 0;
    for (i, &a) in packed.iter().enumerate() {
        for &b in packed[i + 1..].iter().filter(|&&b| b != a) {
            let wide = distance(unpack(a), unpack(b));
            if wide > widest {
                (widest, ends) = (wide, (a.max(b), a.min(b)));
            }
        }
    }
    let colors = palette(ends.0, ends.1);
    let mut out = [0; 8];
    out[..2].copy_from_slice(&ends.0.to_le_bytes());
    out[2..4].copy_from_slice(&ends.1.to_le_bytes());
    for (i, &color) in packed.iter().enumerate() {
        // The first of equals, so a plain tile is all zeros.
        let near = (0..4).min_by_key(|&n| distance(unpack(color), colors[n])).unwrap_or(0);
        out[4 + i / SIDE] |= (near as u8) << (6 - i % SIDE * 2);
    }
    out
}

/// Makes one record per frame, with only the tiles that changed.
pub struct Movie {
    width: usize,
    height: usize,
    first: Vec<Tile>,
    last: Vec<Tile>,
}

impl Movie {
    /// None if the format cannot hold this size.
    pub fn new(width: u16, height: u16) -> Option<Self> {
        let fits = |side: u16| side % 4 == 0 && (4..=1024).contains(&side);
        (fits(width) && fits(height)).then(|| Self {
            width: width.into(),
            height: height.into(),
            first: vec![],
            last: vec![],
        })
    }

    pub fn header(&self, frames: u16, per_second: u8) -> [u8; 10] {
        assert!(frames > 0 && (1..=128).contains(&per_second));
        let [high, low] = frames.to_be_bytes();
        let side = |pixels: usize| (pixels / SIDE - 1) as u8;
        let rate = (u16::from(per_second) * 2 - 1) as u8;
        [b'Q', b'G', b'I', b'F', 0, rate, high, low, side(self.width), side(self.height)]
    }

    /// The next frame, one color per pixel, row by row.
    pub fn frame(&mut self, pixels: &[Rgb]) -> Vec<u8> {
        assert_eq!(pixels.len(), self.width * self.height);
        let across = self.width / SIDE;
        let tiles = (0..across * self.height / SIDE)
            .map(|n| {
                let (x, y) = (n % across * SIDE, n / across * SIDE);
                tile(std::array::from_fn(|i| pixels[(y + i / SIDE) * self.width + x + i % SIDE]))
            })
            .collect();
        self.record(tiles)
    }

    /// Shows the last frame for longer.
    pub fn same(&self) -> Vec<u8> {
        assert!(!self.last.is_empty(), "the first frame has to be a picture");
        vec![0; self.last.len().div_ceil(8)]
    }

    /// Goes after the last frame and leads back to the first one.
    pub fn back(&mut self) -> Vec<u8> {
        self.record(self.first.clone())
    }

    fn record(&mut self, tiles: Vec<Tile>) -> Vec<u8> {
        let mut out = vec![0; tiles.len().div_ceil(8)];
        for (n, tile) in tiles.iter().enumerate() {
            if self.last.get(n) != Some(tile) {
                out[n / 8] |= 0x80 >> (n % 8);
                out.extend(tile);
            }
        }
        if self.first.is_empty() {
            self.first = tiles.clone();
        }
        self.last = tiles;
        out
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Plays a file as described: the frames as RGB565, and how many bytes were used.
    pub(crate) fn play(file: &[u8]) -> (Vec<Vec<u16>>, usize) {
        assert_eq!(file[..5], *b"QGIF\0");
        let frames = u16::from_be_bytes([file[6], file[7]]);
        let (across, down) = (usize::from(file[8]) + 1, usize::from(file[9]) + 1);
        let (mut at, mut out) = (10, vec![]);
        let mut screen = vec![0; across * down * 16];
        for _ in 0..=frames {
            let bitmap = &file[at..at + (across * down).div_ceil(8)];
            at += bitmap.len();
            for n in (0..across * down).filter(|n| bitmap[n / 8] & 0x80 >> (n % 8) != 0) {
                let tile = &file[at..at + 8];
                at += 8;
                let (a, b) = (u16::from_le_bytes([tile[0], tile[1]]), u16::from_le_bytes([tile[2], tile[3]]));
                for i in 0..16 {
                    let choice = tile[4 + i / 4] >> (6 - i % 4 * 2) & 3;
                    let [r, g, b] = palette(a, b)[usize::from(choice)].map(|c| c as u8);
                    screen[(n / across * 4 + i / 4) * across * 4 + n % across * 4 + i % 4] = pack([r, g, b]);
                }
            }
            out.push(screen.clone());
        }
        (out, at)
    }

    #[test]
    fn known_tiles() {
        // By hand from the description: red is f800, blue 001f.
        assert_eq!(tile([[255, 0, 0]; 16]), [0, 0xf8, 0, 0xf8, 0, 0, 0, 0]);
        let mut pixels = [[0, 0, 255]; 16];
        pixels[0] = [255, 0, 0];
        assert_eq!(tile(pixels), [0, 0xf8, 0x1f, 0, 0b00_01_01_01, 0x55, 0x55, 0x55]);
        // A third of the way from white to black.
        let mut pixels = [[255; 3]; 16];
        (pixels[1], pixels[2]) = ([0; 3], [170; 3]);
        pixels[3] = [85; 3];
        assert_eq!(tile(pixels)[4], 0b00_01_10_11);
    }

    #[test]
    fn frames_play_back_and_only_changes_are_stored() {
        let mut movie = Movie::new(200, 480).unwrap();
        assert_eq!(movie.header(258, 10), [b'Q', b'G', b'I', b'F', 0, 19, 1, 2, 49, 119]);
        let mut pixels = vec![[0x1a, 0x1a, 0x2e]; 200 * 480];
        let mut file = movie.header(3, 10).to_vec();
        let mut expected = vec![pixels.clone()];
        let full = movie.frame(&pixels);
        assert_eq!(full.len(), 750 + 6000 * 8);
        file.extend(full);
        // The last pixel, so that a mixed up width or height shows.
        *pixels.last_mut().unwrap() = [255, 0, 0];
        expected.extend([pixels.clone(), pixels.clone(), expected[0].clone()]);
        let small = movie.frame(&pixels);
        assert_eq!(small.len(), 750 + 8);
        file.extend(small);
        assert_eq!(movie.same().len(), 750);
        file.extend(movie.same());
        file.extend(movie.back());
        let (frames, used) = play(&file);
        assert_eq!(used, file.len());
        let expected: Vec<Vec<u16>> = expected.iter().map(|f| f.iter().map(|&c| pack(c)).collect()).collect();
        assert!(frames == expected);
    }

    #[test]
    fn odd_sizes_do_not_fit() {
        for (width, height) in [(0, 480), (201, 480), (200, 135), (1028, 480)] {
            assert!(Movie::new(width, height).is_none());
        }
    }
}
