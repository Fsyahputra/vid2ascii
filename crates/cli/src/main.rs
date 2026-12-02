//! Demo binary: converts an image or an ffmpeg pipe to ASCII on stdout.
//!
//! ```text
//! # one PNG/JPEG frame
//! vid2ascii image frame.png --cols 160 --mode structural
//!
//! # live video from ffmpeg (grayscale frames on stdin)
//! ffmpeg -i in.mp4 -vf fps=24,scale=320:-1 -f rawvideo -pix_fmt gray - \
//!   | vid2ascii pipe --width 320 --height 180 --cols 160
//! ```

use std::io::{self, Read, Write};
use std::process::{Command, Stdio};
use vid2ascii_core::{Config, Engine, Mode};

fn usage() -> ! {
    eprintln!(
        "usage:
  vid2ascii image <path>     [--cols N] [--mode ramp|half|structural] [--sub N] [--aspect F]
  vid2ascii pipe             --width W --height H [--fps N] [--loop] [options]
  vid2ascii demo             [--cols N] [options]

modes: ramp, half, structural (default)
options: --invert, --gamma F, --dither F, --ramp STR
         --clear (redraw in place)  --append (print every frame; default when piped)"
    );
    std::process::exit(2)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        usage();
    }

    let mut cfg = Config {
        cols: 120,
        ..Default::default()
    };
    let mut clear = false;
    let mut width = None;
    let mut height = None;
    let mut fps = 24.0f64;
    let mut path = None;
    let mut input = None;

    let mut i = 1;
    while i < args.len() {
        let arg = args[i].as_str();
        let next = |i: &mut usize| -> String {
            *i += 1;
            args.get(*i).cloned().unwrap_or_else(|| usage())
        };
        match arg {
            "--cols" => cfg.cols = next(&mut i).parse().unwrap_or(120),
            "--sub" => cfg.sub = next(&mut i).parse().unwrap_or(2),
            "--aspect" => cfg.aspect = next(&mut i).parse().unwrap_or(0.5),
            "--gamma" => cfg.gamma = next(&mut i).parse().unwrap_or(1.0),
            "--dither" => cfg.dither = next(&mut i).parse().unwrap_or(0.0),
            "--ramp" => cfg.ramp = Some(next(&mut i)),
            "--invert" => cfg.invert = true,
            "--clear" => clear = true,
            "--append" => clear = false,
            "--fps" => fps = next(&mut i).parse().unwrap_or(24.0),
            "--width" => width = next(&mut i).parse().ok(),
            "--height" => height = next(&mut i).parse().ok(),
            "--mode" => {
                cfg.mode = match next(&mut i).as_str() {
                    "ramp" => Mode::Ramp,
                    "half" | "halfblock" => Mode::HalfBlock,
                    "structural" | "struct" => Mode::Structural,
                    _ => usage(),
                }
            }
            other if !other.starts_with('-') => {
                if path.is_none() {
                    path = Some(other.to_string());
                } else {
                    input = Some(other.to_string());
                }
            }
            _ => usage(),
        }
        i += 1;
    }

    let mut engine = Engine::new(cfg);

    // Animated output only makes sense in place; when piped (or with
    // `--append`) keep every frame so the result is a readable transcript.
    let animated_clear = clear || std::io::IsTerminal::is_terminal(&io::stdout());

    match args[0].as_str() {
        "demo" => run_demo(&mut engine, animated_clear),
        "image" => {
            let path = path.unwrap_or_else(|| usage());
            run_image(&mut engine, &path, clear);
        }
        "pipe" => {
            let (w, h) = match (width, height) {
                (Some(w), Some(h)) => (w, h),
                _ => {
                    eprintln!("pipe needs --width and --height");
                    usage();
                }
            };
            run_pipe(&mut engine, w, h, fps, animated_clear);
        }
        _ => {
            // `vid2ascii <file>` shorthand
            let p = args[0].clone();
            run_image(&mut engine, &p, clear);
        }
    }
    let _ = input;
}

fn output_frame(engine: &mut Engine, clear: bool) {
    let text = engine.text().to_owned();
    let mut stdout = io::stdout().lock();
    if clear {
        // Home the cursor and clear to the end of the screen, so a shorter
        // frame cannot leave stale glyphs behind.
        let _ = stdout.write_all(b"\x1b[H\x1b[J");
    }
    let _ = stdout.write_all(text.as_bytes());
    let _ = stdout.flush();
}

fn run_image(engine: &mut Engine, path: &str, clear: bool) {
    let gray = match decode_frame(path) {
        Some(f) => f,
        None => {
            eprintln!("cannot decode {path}; install ffmpeg");
            std::process::exit(1);
        }
    };
    let _ = engine.frame_gray(&gray.data, gray.width, gray.width, gray.height);
    output_frame(engine, clear);
}

struct GrayFrame {
    data: Vec<u8>,
    width: usize,
    height: usize,
}

fn decode_frame(path: &str) -> Option<GrayFrame> {
    let out = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-i",
            path,
            "-frames:v",
            "1",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "gray",
            "-",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let dims = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height",
            "-of",
            "csv=s=x:p=0",
            path,
        ])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&dims.stdout);
    let (w, h) = text.trim().split_once('x')?;
    let (w, h) = (w.parse().ok()?, h.parse().ok()?);
    if out.stdout.len() < w * h {
        return None;
    }
    Some(GrayFrame {
        data: out.stdout,
        width: w,
        height: h,
    })
}

fn run_pipe(engine: &mut Engine, w: usize, h: usize, fps: f64, clear: bool) {
    engine.set_source(w, h);
    let mut stdin = io::stdin().lock();
    let mut buf = vec![0u8; w * h];
    let frame_time = std::time::Duration::from_secs_f64(1.0 / fps.max(1.0));
    let mut last = std::time::Instant::now();
    loop {
        if stdin.read_exact(&mut buf).is_err() {
            break;
        }
        let _ = engine.frame_gray(&buf, w, w, h);
        output_frame(engine, clear);
        let elapsed = last.elapsed();
        if elapsed < frame_time {
            std::thread::sleep(frame_time - elapsed);
        }
        last = std::time::Instant::now();
    }
}

fn run_demo(engine: &mut Engine, clear: bool) {
    let (w, h) = (480, 270);
    let frame_time = std::time::Duration::from_millis(33);
    let mut frame = vec![0u8; w * h];
    let mut t = 0.0f32;
    loop {
        for y in 0..h {
            for x in 0..w {
                let fx = x as f32 / w as f32;
                let fy = y as f32 / h as f32;
                let cx = 0.5 + 0.30 * (t * 0.7).sin();
                let cy = 0.5 + 0.20 * (t * 0.9).cos();
                let d = ((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt();
                let mut v = 30.0 + 40.0 * (fx + fy);
                if d < 0.22 {
                    v = 235.0 - d / 0.22 * 110.0;
                }
                if (d - 0.22).abs() < 0.012 {
                    v = 70.0;
                }
                if (((x / 4) as i32 + (y / 4) as i32) % 2 == 0) && fx > 0.62 && fy > 0.1 && fy < 0.9
                {
                    v += 45.0;
                }
                frame[y * w + x] = v.clamp(0.0, 255.0) as u8;
            }
        }
        let started = std::time::Instant::now();
        let _ = engine.frame_gray(&frame, w, w, h);
        output_frame(engine, clear);
        t += 0.05;
        if let Some(rest) = frame_time.checked_sub(started.elapsed()) {
            std::thread::sleep(rest);
        }
    }
}

#[allow(dead_code)]
fn read_stdin() -> io::Result<Vec<u8>> {
    let mut buf = Vec::new();
    io::stdin().read_to_end(&mut buf)?;
    Ok(buf)
}
