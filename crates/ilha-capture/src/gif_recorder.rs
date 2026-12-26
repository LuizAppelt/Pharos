use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use gif::{DisposalMethod, Encoder, Frame, Repeat};
use image::RgbaImage;
use serde::{Deserialize, Serialize};

use crate::annotate::annotate;
use crate::capture::{capture_screen_rect, query_cursor_position};
use crate::error::{CaptureError, Result};
use crate::types::{Annotation, Point, Rect, rgb, rgba};

/// Configuration for `GifRecorder` background screen-region recording.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GifRecorderConfig {
    /// Target virtual-screen region to record.
    pub region: Rect,
    /// Target capture frame rate in frames per second (default: `12`, clamped to `1..=50`).
    pub fps: u32,
    /// Maximum frames to capture before stopping automatically (default: `360` = 30s at 12fps).
    pub max_frames: usize,
    /// Maximum wall-clock recording duration before stopping automatically (default: `30s`).
    pub max_duration: Duration,
    /// Overlay a visible mouse cursor indicator when the cursor enters `region` (default: `true`).
    pub draw_cursor_indicator: bool,
    /// Draw a subtle 2px recording border frame on each captured frame (default: `false`).
    pub draw_border_indicator: bool,
    /// NeuQuant palette quantization speed `1..=30` (default: `10`, higher = faster).
    pub quant_speed: i32,
    /// Loop the resulting animated GIF infinitely (default: `true`).
    pub repeat_infinite: bool,
}

impl GifRecorderConfig {
    /// Creates a recorder configuration for `region` with 12 FPS, 30s / 360-frame cap, and cursor indicator enabled.
    pub fn new(region: Rect) -> Self {
        Self {
            region,
            fps: 12,
            max_frames: 360,
            max_duration: Duration::from_secs(30),
            draw_cursor_indicator: true,
            draw_border_indicator: false,
            quant_speed: 10,
            repeat_infinite: true,
        }
    }

    pub fn with_fps(mut self, fps: u32) -> Self {
        self.fps = fps.clamp(1, 50);
        self
    }

    pub fn with_max_frames(mut self, max_frames: usize) -> Self {
        self.max_frames = max_frames.max(1);
        self
    }

    pub fn with_max_duration(mut self, max_duration: Duration) -> Self {
        self.max_duration = max_duration;
        self
    }

    pub fn with_cursor_indicator(mut self, enabled: bool) -> Self {
        self.draw_cursor_indicator = enabled;
        self
    }

    pub fn with_border_indicator(mut self, enabled: bool) -> Self {
        self.draw_border_indicator = enabled;
        self
    }
}

/// Summary statistics returned when `GifRecorder::stop()` finishes encoding the `.gif` file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GifRecordingStats {
    pub output_path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub captured_frames: usize,
    pub encoded_frames: usize,
    pub bytes_written: u64,
    pub duration: Duration,
}

struct TimedFrame {
    image: RgbaImage,
    captured_at: Instant,
}

/// Background animated GIF region recorder controller.
pub struct GifRecorder {
    config: GifRecorderConfig,
    output_path: PathBuf,
    stop_flag: Arc<AtomicBool>,
    frame_counter: Arc<AtomicUsize>,
    started_at: Instant,
    worker: Option<JoinHandle<Result<Vec<TimedFrame>>>>,
}

impl GifRecorder {
    /// Starts capturing `config.region` from the live screen on a background thread at `config.fps`.
    pub fn start(config: GifRecorderConfig, output_path: impl Into<PathBuf>) -> Result<Self> {
        let region = config.region;
        Self::start_with_source(config, output_path, move || {
            let img = capture_screen_rect(region)?;
            let cursor = query_cursor_position();
            Ok((img, cursor))
        })
    }

    /// Starts recording using a custom frame producer returning `(frame_image, optional_global_cursor_pos)`.
    pub fn start_with_source<F>(
        mut config: GifRecorderConfig,
        output_path: impl Into<PathBuf>,
        mut frame_source: F,
    ) -> Result<Self>
    where
        F: FnMut() -> Result<(RgbaImage, Option<(i32, i32)>)> + Send + 'static,
    {
        if config.region.is_empty() {
            return Err(CaptureError::InvalidRegion {
                message: format!("GIF recording region cannot be empty: {:?}", config.region),
            });
        }
        if config.region.width > u32::from(u16::MAX) || config.region.height > u32::from(u16::MAX) {
            return Err(CaptureError::InvalidRegion {
                message: format!(
                    "GIF format supports max 65535x65535 dimensions, got {}x{}",
                    config.region.width, config.region.height
                ),
            });
        }

        config.fps = config.fps.clamp(1, 50);
        config.max_frames = config.max_frames.max(1);
        config.quant_speed = config.quant_speed.clamp(1, 30);

        let stop_flag = Arc::new(AtomicBool::new(false));
        let frame_counter = Arc::new(AtomicUsize::new(0));
        let started_at = Instant::now();

        let worker_stop = Arc::clone(&stop_flag);
        let worker_counter = Arc::clone(&frame_counter);
        let worker_cfg = config.clone();

        let handle = thread::Builder::new()
            .name("ilha-gif-recorder".into())
            .spawn(move || -> Result<Vec<TimedFrame>> {
                let frame_interval =
                    Duration::from_secs_f64(1.0 / f64::from(worker_cfg.fps.max(1)));
                let loop_start = Instant::now();
                let mut frames = Vec::with_capacity(worker_cfg.max_frames.min(128));
                let mut next_tick = loop_start;

                while !worker_stop.load(Ordering::Acquire) {
                    if frames.len() >= worker_cfg.max_frames {
                        break;
                    }
                    if !frames.is_empty() && loop_start.elapsed() >= worker_cfg.max_duration {
                        break;
                    }

                    let (mut frame_img, cursor_global) = match frame_source() {
                        Ok(pair) => pair,
                        Err(e) => {
                            if frames.is_empty() {
                                return Err(e);
                            }
                            break;
                        }
                    };

                    apply_frame_indicators(&mut frame_img, &worker_cfg, cursor_global);

                    frames.push(TimedFrame {
                        image: frame_img,
                        captured_at: Instant::now(),
                    });
                    worker_counter.fetch_add(1, Ordering::Release);

                    if frames.len() >= worker_cfg.max_frames
                        || loop_start.elapsed() >= worker_cfg.max_duration
                    {
                        break;
                    }

                    next_tick += frame_interval;
                    let now = Instant::now();
                    if next_tick > now {
                        let remaining = next_tick - now;
                        // Sleep in short slices so `stop()` wakes up promptly without lag
                        let mut slept = Duration::ZERO;
                        let slice = Duration::from_millis(10);
                        while slept < remaining && !worker_stop.load(Ordering::Acquire) {
                            let step = slice.min(remaining - slept);
                            thread::sleep(step);
                            slept += step;
                        }
                    } else {
                        next_tick = now;
                    }
                }

                worker_stop.store(true, Ordering::Release);
                Ok(frames)
            })
            .map_err(|e| CaptureError::Gif(format!("failed to spawn GIF recorder thread: {e}")))?;

        Ok(Self {
            config,
            output_path: output_path.into(),
            stop_flag,
            frame_counter,
            started_at,
            worker: Some(handle),
        })
    }

    /// Returns `true` if the background capture loop is still actively recording.
    pub fn is_recording(&self) -> bool {
        !self.stop_flag.load(Ordering::Acquire)
    }

    /// Returns the number of frames captured so far.
    pub fn captured_frame_count(&self) -> usize {
        self.frame_counter.load(Ordering::Acquire)
    }

    /// Signals the background capture loop to finish, encodes the compact `.gif` to disk, and returns recording stats.
    pub fn stop(mut self) -> Result<GifRecordingStats> {
        self.stop_flag.store(true, Ordering::Release);
        let duration = self.started_at.elapsed();

        let handle = self
            .worker
            .take()
            .ok_or_else(|| CaptureError::Gif("GIF recorder already stopped".into()))?;

        let timed_frames = handle
            .join()
            .map_err(|_| CaptureError::Gif("GIF recorder worker thread panicked".into()))??;

        if timed_frames.is_empty() {
            return Err(CaptureError::Gif(
                "no frames were captured before stop()".into(),
            ));
        }

        if let Some(parent) = self.output_path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }

        let width = timed_frames[0].image.width();
        let height = timed_frames[0].image.height();
        let captured_frames = timed_frames.len();

        let default_delay_cs = fps_to_delay_centiseconds(self.config.fps);
        let mut delays_cs = Vec::with_capacity(captured_frames);
        for idx in 0..captured_frames {
            if idx + 1 < captured_frames {
                let dt = timed_frames[idx + 1]
                    .captured_at
                    .saturating_duration_since(timed_frames[idx].captured_at);
                let cs = ((dt.as_millis() + 5) / 10).clamp(2, u128::from(u16::MAX)) as u16;
                delays_cs.push(cs);
            } else {
                delays_cs.push(default_delay_cs);
            }
        }

        let images: Vec<RgbaImage> = timed_frames.into_iter().map(|t| t.image).collect();
        let file = File::create(&self.output_path)?;
        let mut writer = BufWriter::new(file);
        let encoded_frames = encode_frames_compact(
            &mut writer,
            &images,
            &delays_cs,
            self.config.quant_speed,
            self.config.repeat_infinite,
        )?;
        writer.flush()?;
        let bytes_written = fs::metadata(&self.output_path)
            .map(|m| m.len())
            .unwrap_or(0);

        Ok(GifRecordingStats {
            output_path: self.output_path.clone(),
            width,
            height,
            captured_frames,
            encoded_frames,
            bytes_written,
            duration,
        })
    }
}

impl Drop for GifRecorder {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Release);
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

fn apply_frame_indicators(
    frame: &mut RgbaImage,
    config: &GifRecorderConfig,
    cursor_global: Option<(i32, i32)>,
) {
    let mut ops: Vec<Annotation> = Vec::new();

    if config.draw_cursor_indicator
        && let Some((gx, gy)) = cursor_global
    {
        let lx = gx - config.region.x;
        let ly = gy - config.region.y;
        if lx >= -8
            && ly >= -8
            && lx < frame.width() as i32 + 8
            && ly < frame.height() as i32 + 8
        {
            // Subtle translucent cursor halo + crisp pointer arrow pointing to exact cursor tip `(lx, ly)`
            ops.push(Annotation::NumberMarker {
                center: Point::new(lx, ly),
                number: 0,
                color: rgba(255, 214, 10, 72),
                radius: 9,
            });
            ops.push(Annotation::Arrow {
                from: Point::new(lx + 11, ly + 14),
                to: Point::new(lx, ly),
                color: rgb(245, 247, 250),
                thickness: 2,
            });
        }
    }

    if config.draw_border_indicator && frame.width() >= 4 && frame.height() >= 4 {
        ops.push(Annotation::RectOutline {
            rect: Rect::new(0, 0, frame.width(), frame.height()),
            color: rgba(239, 68, 68, 220),
            thickness: 2,
        });
    }

    if !ops.is_empty() {
        annotate(frame, &ops);
    }
}

#[inline]
fn fps_to_delay_centiseconds(fps: u32) -> u16 {
    let clamped = fps.clamp(1, 50);
    // Minimum 2 centiseconds (20ms) avoids browsers throttling 0/1cs GIF delays to 100ms
    ((100 + clamped / 2) / clamped).max(2) as u16
}

/// Computes the minimal bounding rectangle `(left, top, width, height)` of pixels that changed between `prev` and `curr`.
fn diff_bounding_box(prev: &RgbaImage, curr: &RgbaImage) -> Option<(u16, u16, u16, u16)> {
    if prev.dimensions() != curr.dimensions() {
        return Some((0, 0, curr.width() as u16, curr.height() as u16));
    }
    let w = curr.width();
    let h = curr.height();
    let prev_raw = prev.as_raw();
    let curr_raw = curr.as_raw();

    let mut min_x = w;
    let mut min_y = h;
    let mut max_x = 0u32;
    let mut max_y = 0u32;
    let mut changed = false;

    for y in 0..h {
        let row_offset = (y as usize) * (w as usize) * 4;
        for x in 0..w {
            let idx = row_offset + (x as usize) * 4;
            if prev_raw[idx..idx + 4] != curr_raw[idx..idx + 4] {
                changed = true;
                if x < min_x {
                    min_x = x;
                }
                if x > max_x {
                    max_x = x;
                }
                if y < min_y {
                    min_y = y;
                }
                if y > max_y {
                    max_y = y;
                }
            }
        }
    }

    if !changed {
        None
    } else {
        Some((
            min_x as u16,
            min_y as u16,
            (max_x - min_x + 1) as u16,
            (max_y - min_y + 1) as u16,
        ))
    }
}

fn extract_subrect_opaque_rgba(
    img: &RgbaImage,
    left: u16,
    top: u16,
    width: u16,
    height: u16,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(usize::from(width) * usize::from(height) * 4);
    for dy in 0..u32::from(height) {
        let y = u32::from(top) + dy;
        for dx in 0..u32::from(width) {
            let x = u32::from(left) + dx;
            let [r, g, b, _a] = img.get_pixel(x, y).0;
            // Opaque screen frames avoid unintended 1-bit transparent holes in `DisposalMethod::Keep`
            out.extend_from_slice(&[r, g, b, 255]);
        }
    }
    out
}

fn encode_frames_compact<W: Write>(
    writer: W,
    frames: &[RgbaImage],
    delays_cs: &[u16],
    quant_speed: i32,
    repeat_infinite: bool,
) -> Result<usize> {
    let Some(first) = frames.first() else {
        return Err(CaptureError::Gif("cannot encode GIF with zero frames".into()));
    };
    let full_w = u16::try_from(first.width()).map_err(|_| CaptureError::InvalidRegion {
        message: "GIF frame width exceeds u16::MAX".into(),
    })?;
    let full_h = u16::try_from(first.height()).map_err(|_| CaptureError::InvalidRegion {
        message: "GIF frame height exceeds u16::MAX".into(),
    })?;
    if full_w == 0 || full_h == 0 {
        return Err(CaptureError::InvalidRegion {
            message: "GIF frame dimensions must be non-zero".into(),
        });
    }

    for f in frames.iter().skip(1) {
        if f.dimensions() != first.dimensions() {
            return Err(CaptureError::Gif(format!(
                "inconsistent GIF frame dimensions: expected {:?}, got {:?}",
                first.dimensions(),
                f.dimensions()
            )));
        }
    }

    let speed = quant_speed.clamp(1, 30);
    let mut encoder = Encoder::new(writer, full_w, full_h, &[])
        .map_err(|e| CaptureError::Gif(format!("GIF encoder init failed: {e}")))?;
    if repeat_infinite {
        encoder
            .set_repeat(Repeat::Infinite)
            .map_err(|e| CaptureError::Gif(format!("GIF set_repeat failed: {e}")))?;
    }

    let mut first_rgba = extract_subrect_opaque_rgba(first, 0, 0, full_w, full_h);
    let mut pending = Frame::from_rgba_speed(full_w, full_h, &mut first_rgba, speed);
    pending.delay = delays_cs.first().copied().unwrap_or(8);
    pending.dispose = DisposalMethod::Keep;
    let mut prev_img = first;
    let mut encoded_count = 0usize;

    for (idx, curr) in frames.iter().enumerate().skip(1) {
        let delay = delays_cs.get(idx).copied().unwrap_or(8);
        match diff_bounding_box(prev_img, curr) {
            None => {
                // Identical consecutive frame: coalesce delay into pending frame for compact output
                pending.delay = pending.delay.saturating_add(delay);
            }
            Some((left, top, sub_w, sub_h)) => {
                encoder
                    .write_frame(&pending)
                    .map_err(|e| CaptureError::Gif(format!("GIF write_frame failed: {e}")))?;
                encoded_count += 1;

                let mut sub_rgba = extract_subrect_opaque_rgba(curr, left, top, sub_w, sub_h);
                let mut next_frame = Frame::from_rgba_speed(sub_w, sub_h, &mut sub_rgba, speed);
                next_frame.left = left;
                next_frame.top = top;
                next_frame.delay = delay;
                next_frame.dispose = DisposalMethod::Keep;
                pending = next_frame;
                prev_img = curr;
            }
        }
    }

    encoder
        .write_frame(&pending)
        .map_err(|e| CaptureError::Gif(format!("GIF write_frame (final) failed: {e}")))?;
    encoded_count += 1;

    Ok(encoded_count)
}

/// Encodes a slice of `RgbaImage` frames into an in-memory animated GIF byte buffer at `fps`.
pub fn encode_gif_to_vec(frames: &[RgbaImage], fps: u32) -> Result<Vec<u8>> {
    let delay = fps_to_delay_centiseconds(fps);
    let delays = vec![delay; frames.len()];
    let mut buf = Vec::new();
    encode_frames_compact(&mut buf, frames, &delays, 10, true)?;
    Ok(buf)
}

/// Encodes a slice of `RgbaImage` frames into a compact `.gif` file at `path`, returning bytes written.
pub fn encode_gif_to_file(
    frames: &[RgbaImage],
    fps: u32,
    path: impl AsRef<Path>,
) -> Result<u64> {
    let path = path.as_ref();
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let delay = fps_to_delay_centiseconds(fps);
    let delays = vec![delay; frames.len()];
    let file = File::create(path)?;
    let mut writer = BufWriter::new(file);
    encode_frames_compact(&mut writer, frames, &delays, 10, true)?;
    writer.flush()?;
    Ok(fs::metadata(path).map(|m| m.len()).unwrap_or(0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;
    use std::io::Cursor;

    #[test]
    fn encode_gif_to_vec_encodes_multiframe_animation_and_coalesces_duplicates() {
        let mut frames = Vec::new();
        for step in 0..4u32 {
            let mut img = RgbaImage::from_pixel(48, 36, Rgba(rgb(18, 20, 26)));
            // Moving emerald square across frames
            let x0 = 4 + step * 8;
            for y in 10..22u32 {
                for x in x0..(x0 + 8) {
                    img.put_pixel(x, y, Rgba(rgb(16, 185, 129)));
                }
            }
            frames.push(img);
        }
        // Append an identical duplicate of frame 3 to verify duplicate coalescing
        frames.push(frames[3].clone());

        let gif_bytes = encode_gif_to_vec(&frames, 12).expect("encode gif bytes");
        assert!(gif_bytes.starts_with(b"GIF89a"));

        let mut opts = gif::DecodeOptions::new();
        opts.set_color_output(gif::ColorOutput::RGBA);
        let mut decoder = opts.read_info(Cursor::new(&gif_bytes)).expect("decode gif");
        assert_eq!(decoder.width(), 48);
        assert_eq!(decoder.height(), 36);

        let mut decoded_delays = Vec::new();
        let mut sub_widths = Vec::new();
        while let Some(f) = decoder.read_next_frame().expect("next gif frame") {
            decoded_delays.push(f.delay);
            sub_widths.push(f.width);
        }

        // 5 input frames with last 2 identical -> 4 encoded GIF frames, with last frame delay doubled!
        assert_eq!(decoded_delays.len(), 4);
        assert_eq!(decoded_delays[0], 8);
        assert_eq!(decoded_delays[3], 16);
        // Delta sub-frames after frame 0 should be cropped narrower than the full 48px canvas!
        assert_eq!(sub_widths[0], 48);
        assert!(sub_widths[1] < 48);
    }

    #[test]
    fn gif_recorder_background_loop_records_cursor_and_border_and_writes_temp_file() {
        let out_dir =
            std::env::temp_dir().join(format!("ilha_gif_rec_{}", std::process::id()));
        let gif_path = out_dir.join("region_demo.gif");

        let cfg = GifRecorderConfig::new(Rect::new(100, 200, 64, 48))
            .with_fps(25)
            .with_max_frames(6)
            .with_max_duration(Duration::from_secs(5))
            .with_cursor_indicator(true)
            .with_border_indicator(true);

        let mut tick = 0u32;
        let recorder = GifRecorder::start_with_source(cfg, &gif_path, move || {
            let mut img = RgbaImage::from_pixel(64, 48, Rgba(rgb(24, 26, 32)));
            let bar_x = (tick * 7) % 50;
            for y in 16..32u32 {
                for x in bar_x..(bar_x + 10) {
                    img.put_pixel(x, y, Rgba(rgb(59, 130, 246)));
                }
            }
            let cursor = Some((115 + (tick as i32) * 4, 222));
            tick += 1;
            Ok((img, cursor))
        })
        .expect("start gif recorder");

        // Wait briefly for background worker to hit max_frames (6 frames @ 25fps ~= 200ms)
        let deadline = Instant::now() + Duration::from_secs(3);
        while recorder.captured_frame_count() < 4 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(15));
        }

        let stats = recorder.stop().expect("stop and encode gif");
        assert!(stats.captured_frames >= 4 && stats.captured_frames <= 6);
        assert!(stats.encoded_frames >= 4);
        assert_eq!((stats.width, stats.height), (64, 48));
        assert!(stats.bytes_written > 64);
        assert!(gif_path.exists());

        // Decode file from disk to verify integrity
        let file = File::open(&gif_path).expect("open output gif");
        let mut decoder = gif::DecodeOptions::new()
            .read_info(file)
            .expect("decode saved gif");
        assert_eq!((decoder.width(), decoder.height()), (64, 48));
        let first = decoder
            .read_next_frame()
            .expect("decode frame 0")
            .expect("frame 0 present");
        assert_eq!((first.width, first.height), (64, 48));

        let _ = fs::remove_dir_all(&out_dir);
    }
}
