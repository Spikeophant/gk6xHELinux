//! What the computer plays, as bars on the keyboard. Listens to the sound output with
//! parec, never to a microphone. The sound is only measured and not kept.
use gk68::rgb::for_leds;
use gk68::semitek::keys::places;
use gk68::semitek::light::Picture;
use gk68::theme::Rgb;
use std::io::{Error, Read, Result};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const RATE: usize = 16000;
/// Samples that are looked at, 64 ms.
const WINDOW: usize = 1024;
/// One for each key of the top row, about.
const COLUMNS: usize = 15;
const ROWS: f32 = 5.0;
const LOWEST: f32 = 50.0;
const HIGHEST: f32 = 7000.0;
/// What is this much quieter than the loudest is dark.
const RANGE: f32 = 30.0;
/// Bars fall by this part of the keyboard in a second.
const FALL: f32 = 2.5;
/// Below this it counts as silence. 1 is the loudest possible.
const SILENCE: f32 = 0.0005;
/// The theme comes back after this long without sound.
const PATIENCE: Duration = Duration::from_secs(3);
/// From the space bar up. CyberPastel: purple, lilac, orchid, cyan.
const COLORS: [Rgb; 5] =
    [[0x78, 0x50, 0xdc], [0x78, 0x50, 0xdc], [0xc8, 0xa5, 0xff], [0xf0, 0x91, 0xeb], [0x64, 0xe1, 0xd2]];
/// Of keys above the bars, so that all can still be seen.
const DIM: f32 = 0.05;

type Bars = [f32; COLUMNS];

/// Turns sound into bars from 0 to 1.
struct Meter {
    /// A whole turn of a cosine, and a bell that hides the ends of the window.
    turn: Vec<f32>,
    bell: Vec<f32>,
    bars: Bars,
    /// The loudest lately, so quiet music fills the keyboard too.
    peak: f32,
    heard: Option<Instant>,
    last: Option<Instant>,
}

impl Meter {
    fn new() -> Self {
        let angle = |n: usize| n as f32 / WINDOW as f32 * std::f32::consts::TAU;
        Self {
            turn: (0..WINDOW).map(|n| angle(n).cos()).collect(),
            bell: (0..WINDOW).map(|n| 0.5 - 0.5 * angle(n).cos()).collect(),
            bars: [0.0; COLUMNS],
            peak: 0.0,
            heard: None,
            last: None,
        }
    }

    /// Strength of every column. High tones are weaker in music, so they count more.
    fn strengths(&self, sound: &[f32]) -> Bars {
        let edge = |column: usize| {
            let hertz = LOWEST * (HIGHEST / LOWEST).powf(column as f32 / COLUMNS as f32);
            (hertz * WINDOW as f32 / RATE as f32).round() as usize
        };
        std::array::from_fn(|column| {
            // The lowest columns are narrower than one step of the window.
            let from = edge(column).max(3 + column);
            let to = edge(column + 1).max(from + 1);
            let strongest = (from..to).map(|step| {
                let (mut x, mut y) = (0.0, 0.0);
                for (n, (sample, bell)) in sound.iter().zip(&self.bell).enumerate() {
                    let at = n * step % WINDOW;
                    x += sample * bell * self.turn[at];
                    // A sine is a cosine a quarter later.
                    y += sample * bell * self.turn[(at + WINDOW / 4) % WINDOW];
                }
                f32::hypot(x, y) * (step as f32).sqrt()
            });
            strongest.fold(0.0, f32::max)
        })
    }

    /// None once it has been silent for a while.
    fn read(&mut self, sound: &[f32], now: Instant) -> Option<Bars> {
        let passed = self.last.map_or(0.0, |last| now.saturating_duration_since(last).as_secs_f32());
        self.last = Some(now);
        let loud = (sound.iter().map(|s| s * s).sum::<f32>() / WINDOW as f32).sqrt() > SILENCE;
        let mut strengths = [0.0; COLUMNS];
        if loud && sound.len() == WINDOW {
            self.heard = Some(now);
            strengths = self.strengths(sound);
        }
        let strongest = strengths.iter().copied().fold(0.0, f32::max);
        // Halves in about 3 seconds.
        self.peak = (self.peak * 0.8f32.powf(passed)).max(strongest);
        for (bar, strength) in self.bars.iter_mut().zip(strengths) {
            let level = 1.0 + 20.0 * (strength / self.peak.max(f32::MIN_POSITIVE)).log10() / RANGE;
            *bar = (*bar - FALL * passed).max(level).clamp(0.0, 1.0);
        }
        if self.heard.is_none_or(|heard| now.saturating_duration_since(heard) > PATIENCE) {
            self.peak = 0.0;
            return None;
        }
        Some(self.bars)
    }
}

fn draw(bars: &Bars, picture: &mut Picture) {
    for (light, x, y) in places() {
        let bar = bars[(x as usize).min(COLUMNS - 1)];
        // Rows count from the top, bars from the bottom.
        let row = ROWS - 0.5 - y;
        let much = (bar * ROWS - row).clamp(DIM, 1.0);
        // In steps, or every small change would be sent.
        let much = (much * 16.0).ceil() / 16.0;
        picture[light] = for_leds(COLORS[row as usize]).map(|c| (f32::from(c) * much) as u8);
    }
}

/// The newest samples, and when they came.
type Heard = Arc<Mutex<(Vec<f32>, Option<Instant>)>>;

fn keep(heard: &Heard, new: &[u8]) {
    let mut heard = heard.lock().unwrap_or_else(|e| e.into_inner());
    let samples = new.as_chunks::<2>().0.iter().map(|s| f32::from(i16::from_le_bytes(*s)) / 32768.0);
    heard.0.extend(samples);
    let old = heard.0.len().saturating_sub(WINDOW);
    heard.0.drain(..old);
    heard.1 = Some(Instant::now());
}

pub struct Music {
    parec: Child,
    heard: Heard,
    meter: Meter,
    ended: bool,
}

impl Music {
    pub fn listen() -> Result<Self> {
        let mut parec = Command::new("parec")
            // The monitor of an output is what it plays.
            .args(["--device=@DEFAULT_MONITOR@", "--raw", "--format=s16le", "--channels=1", "--latency-msec=20"])
            .arg(format!("--rate={RATE}"))
            .args(["--client-name=gk68-notify", "--stream-name=Lights of the keyboard"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| Error::other(format!("Cannot run parec, which is in pulseaudio-utils: {e}")))?;
        let mut sound = parec.stdout.take().expect("piped above");
        let heard = Heard::default();
        let to = heard.clone();
        std::thread::spawn(move || {
            // Whole samples each time, 10 ms.
            let mut new = [0; RATE / 100 * 2];
            while sound.read_exact(&mut new).is_ok() {
                keep(&to, &new);
            }
        });
        Ok(Self { parec, heard, meter: Meter::new(), ended: false })
    }

    /// Draws bars over the picture while there is sound.
    pub fn play(&mut self, picture: &mut Picture, now: Instant) {
        if !self.ended && !matches!(self.parec.try_wait(), Ok(None)) {
            self.ended = true;
            println!("parec ended, so there is no more music on the keyboard");
        }
        let sound = {
            let heard = self.heard.lock().unwrap_or_else(|e| e.into_inner());
            // An output that plays nothing may send nothing at all.
            let fresh = heard.1.is_some_and(|at| at.elapsed() < Duration::from_millis(200));
            if fresh { heard.0.clone() } else { vec![] }
        };
        if let Some(bars) = self.meter.read(&sound, now) {
            draw(&bars, picture);
        }
    }
}

impl Drop for Music {
    fn drop(&mut self) {
        let _ = self.parec.kill();
        let _ = self.parec.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gk68::semitek::light::DARK;

    fn tone(hertz: f32, loud: f32) -> Vec<f32> {
        (0..WINDOW).map(|n| loud * (n as f32 / RATE as f32 * hertz * std::f32::consts::TAU).sin()).collect()
    }

    fn highest(bars: &Bars) -> usize {
        (0..COLUMNS).max_by(|&a, &b| bars[a].total_cmp(&bars[b])).unwrap()
    }

    #[test]
    fn tones_go_from_left_to_right() {
        let column = |hertz| highest(&Meter::new().strengths(&tone(hertz, 0.5)));
        let all: Vec<_> = [50.0, 100.0, 200.0, 400.0, 800.0, 1600.0, 3200.0, 6400.0].map(column).into();
        assert_eq!((all[0], all[7]), (0, 14));
        assert!(all.is_sorted_by(|a, b| a < b), "{all:?}");
    }

    #[test]
    fn quiet_music_fills_the_keyboard_too() {
        for loud in [0.01, 0.9] {
            let bars = Meter::new().read(&tone(800.0, loud), Instant::now()).unwrap();
            assert!(bars[highest(&bars)] > 0.99, "{loud}");
            assert!(bars[0] == 0.0 && bars[14] == 0.0, "{loud}: {bars:?}");
        }
    }

    #[test]
    fn bars_fall_and_then_the_theme_is_back() {
        let (mut meter, start) = (Meter::new(), Instant::now());
        let at = |ms| start + Duration::from_millis(ms);
        assert!(meter.read(&vec![0.0; WINDOW], start).is_none(), "nothing was heard yet");
        let up = meter.read(&tone(800.0, 0.5), at(20)).unwrap();
        let column = highest(&up);
        let later = meter.read(&vec![0.0; WINDOW], at(220)).unwrap();
        assert!((up[column] - later[column] - 0.5).abs() < 0.01, "{later:?}");
        assert_eq!(meter.read(&[], at(1000)).unwrap(), [0.0; COLUMNS]);
        assert!(meter.read(&[], at(3100)).is_none());
        assert!(meter.read(&tone(800.0, 0.5), at(3200)).is_some());
    }

    #[test]
    fn bars_stand_on_the_space_bar() {
        let mut bars = [0.0; COLUMNS];
        // Two columns up to the middle row, since Shift is wide, and the last one whole.
        (bars[0], bars[1], bars[14]) = (0.6, 0.6, 1.0);
        let mut picture = DARK;
        draw(&bars, &mut picture);
        let lit = |light: usize| picture[light].iter().any(|c| *c > 100);
        // Left Ctrl, Shift and Caps Lock, but not Tab and Escape. On the right, Backspace to Right.
        assert!(lit(88) && lit(66) && lit(44) && !lit(22) && !lit(0));
        assert!(lit(14) && lit(102) && !lit(94));
        assert!(places().all(|(light, ..)| picture[light] != [0; 3]), "all can be seen");
    }

    #[test]
    fn only_the_newest_sound_is_kept() {
        let heard = Heard::default();
        for value in [1i16, 2, 3] {
            keep(&heard, &value.to_le_bytes().repeat(600));
        }
        let heard = heard.lock().unwrap();
        assert_eq!((heard.0.len(), heard.0[0], heard.0[1023]), (WINDOW, 2.0 / 32768.0, 3.0 / 32768.0));
    }
}
