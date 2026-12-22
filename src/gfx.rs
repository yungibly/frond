use crate::paint::{night, pal};
use base64::Engine;
use std::cell::RefCell;
use std::io::Write;
use std::path::{Path, PathBuf};

/// A picture made ready for the screen: its file, the cells it fills, whether
/// it was made for the night page, and what is sent to the terminal.
type Kept = (PathBuf, usize, usize, bool, Vec<u8>);

/// Pictures, for terminals that can show them (the kitty graphics protocol).
/// Everywhere else frond shows the caption and carries on.
pub struct Gfx {
    pub ok: bool,
    cache: RefCell<Vec<Kept>>,
}

/// What goes to the terminal to hand it a picture: the bytes pressed
/// small and sent in pieces, as the protocol asks.
fn parcel(head: &str, raw: &[u8]) -> Option<Vec<u8>> {
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    z.write_all(raw).ok()?;
    let packed = base64::engine::general_purpose::STANDARD.encode(z.finish().ok()?);
    let mut out = Vec::with_capacity(packed.len() + packed.len() / 64 + 128);
    let chunks: Vec<&[u8]> = packed.as_bytes().chunks(4096).collect();
    for (i, chunk) in chunks.iter().enumerate() {
        let more = u8::from(i + 1 < chunks.len());
        if i == 0 {
            let _ = write!(out, "\x1b_G{head},m={more};");
        } else {
            let _ = write!(out, "\x1b_Gm={more};");
        }
        out.extend_from_slice(chunk);
        out.extend_from_slice(b"\x1b\\");
    }
    Some(out)
}

fn read_reply(wait_ms: i32) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 256];
    loop {
        let mut fds = libc::pollfd { fd: 0, events: libc::POLLIN, revents: 0 };
        // SAFETY: one valid pollfd, and a buffer of the length given.
        let ready = unsafe { libc::poll(&mut fds, 1, wait_ms) };
        if ready <= 0 {
            break;
        }
        let n = unsafe { libc::read(0, chunk.as_mut_ptr().cast(), chunk.len()) };
        if n <= 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n as usize]);
        // The terminal's answer to "what are you" comes last and ends in c.
        if buf.windows(3).any(|w| w == b"\x1b[?") && buf.ends_with(b"c") {
            break;
        }
    }
    buf
}

impl Gfx {
    pub fn none() -> Gfx {
        Gfx { ok: false, cache: RefCell::new(Vec::new()) }
    }

    /// Asks the terminal, once, whether it can show pictures.
    pub fn detect() -> Gfx {
        let mut g = Gfx::none();
        // SAFETY: plain queries about our own standard streams.
        let tty = unsafe { libc::isatty(0) == 1 && libc::isatty(1) == 1 };
        // The bare console shows no pictures, and older ones print the question.
        let console = std::env::var("TERM").is_ok_and(|t| t == "linux");
        if !tty || console || ratatui::crossterm::terminal::enable_raw_mode().is_err() {
            return g;
        }
        let mut out = std::io::stdout();
        let _ = out.write_all(b"\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\\x1b[c");
        let _ = out.flush();
        let reply = read_reply(400);
        let _ = ratatui::crossterm::terminal::disable_raw_mode();
        g.ok = reply.windows(8).any(|w| w == b"_Gi=31;O");
        g
    }

    /// Detection, unless FROND_GRAPHICS says 1 or 0.
    pub fn start() -> Gfx {
        match std::env::var("FROND_GRAPHICS").as_deref() {
            Ok("1") => Gfx { ok: true, ..Gfx::none() },
            Ok("0") => Gfx::none(),
            _ => Gfx::detect(),
        }
    }

    /// The size of one character cell in pixels.
    pub fn cell(&self) -> (u32, u32) {
        match ratatui::crossterm::terminal::window_size() {
            Ok(ws) if ws.width > 0 && ws.height > 0 && ws.columns > 0 && ws.rows > 0 => {
                ((ws.width / ws.columns).max(1) as u32, (ws.height / ws.rows).max(1) as u32)
            }
            _ => (8, 16),
        }
    }

    /// Width of a cell over its height. None when pictures can't be shown.
    pub fn aspect(&self) -> Option<f32> {
        if !self.ok {
            return None;
        }
        let (w, h) = self.cell();
        Some(w as f32 / h as f32)
    }

    pub fn clear(&self, out: &mut impl Write) {
        if self.ok {
            let _ = out.write_all(b"\x1b_Ga=d,d=A,q=2\x1b\\");
        }
    }

    /// The picture as it will sit on the page: fitted to its box and printed
    /// in the page's own ink, so white is paper and black is the black of
    /// the type, not a white card pasted on. At night it is the same picture
    /// by a dimmer light.
    pub fn compose(path: &Path, cols: usize, rows: usize, cell: (u32, u32)) -> Option<(u32, u32, Vec<u8>)> {
        let (cw, ch) = cell;
        let bw = (cols as u32 * cw).clamp(8, 3200);
        let bh = (rows as u32 * ch).clamp(8, 3200);
        let img = image::open(path).ok()?.to_rgba8();
        let (iw, ih) = img.dimensions();
        if iw == 0 || ih == 0 {
            return None;
        }
        let scale = (bw as f32 / iw as f32).min(bh as f32 / ih as f32);
        let nw = ((iw as f32 * scale).round() as u32).clamp(1, bw);
        let nh = ((ih as f32 * scale).round() as u32).clamp(1, bh);
        let small = image::imageops::resize(&img, nw, nh, image::imageops::FilterType::CatmullRom);
        let p = pal();
        let light = [p.light.0 as i32, p.light.1 as i32, p.light.2 as i32];
        let shade = [p.shade.0 as i32, p.shade.1 as i32, p.shade.2 as i32];
        let mut canvas = vec![0u8; (bw * bh * 3) as usize];
        for px in canvas.chunks_exact_mut(3) {
            px.copy_from_slice(&[p.paper.0, p.paper.1, p.paper.2]);
        }
        let (ox, oy) = ((bw - nw) / 2, (bh - nh) / 2);
        for (x, y, px) in small.enumerate_pixels() {
            let a = px[3] as i32;
            let at = (((y + oy) * bw + x + ox) * 3) as usize;
            for k in 0..3 {
                let v = (px[k] as i32 * a + 255 * (255 - a)) / 255;
                canvas[at + k] = (shade[k] + (light[k] - shade[k]) * v / 255) as u8;
            }
        }
        Some((bw, bh, canvas))
    }

    fn prepare(&self, path: &Path, cols: usize, rows: usize, quiet: bool) -> Option<Vec<u8>> {
        let (bw, bh, canvas) = Gfx::compose(path, cols, rows, self.cell())?;
        let q = if quiet { ",q=2" } else { ",i=7" };
        parcel(&format!("a=T,f=24,o=z,s={bw},v={bh},c={cols},r={rows},C=1{q}"), &canvas)
    }

    /// Draws a picture with its top-left corner at the given cell.
    pub fn show(&self, out: &mut impl Write, path: &Path, x: u16, y: u16, cols: usize, rows: usize) {
        if !self.ok {
            return;
        }
        let hit = self
            .cache
            .borrow()
            .iter()
            .find(|e| e.0 == path && e.1 == cols && e.2 == rows && e.3 == night())
            .map(|e| e.4.clone());
        let data = match hit {
            Some(d) => d,
            None => {
                let Some(d) = self.prepare(path, cols, rows, true) else { return };
                let mut cache = self.cache.borrow_mut();
                if cache.len() >= 8 {
                    cache.remove(0);
                }
                cache.push((path.to_path_buf(), cols, rows, night(), d.clone()));
                d
            }
        };
        let _ = write!(out, "\x1b[{};{}H", y + 1, x + 1);
        let _ = out.write_all(&data);
    }

    /// Hands the terminal a picture to keep under a number, without
    /// showing it yet. A page that scrolls shows its pictures again and
    /// again, a little higher or lower each time, and they are too much
    /// to send each time.
    pub fn send(&self, out: &mut impl Write, id: u32, img: &image::RgbaImage) {
        let (w, h) = img.dimensions();
        if let (true, Some(data)) = (self.ok, parcel(&format!("a=t,f=32,o=z,i={id},s={w},v={h},q=2"), img.as_raw())) {
            let _ = out.write_all(&data);
        }
    }

    /// Shows a picture the terminal is keeping, or a part of it, over a
    /// box of cells. One marked as over lies on top of the others.
    pub fn place(&self, out: &mut impl Write, id: u32, at: (u16, u16), cells: (u16, u16), part: (u32, u32, u32, u32), over: bool) {
        if self.ok {
            let (x, y, w, h) = part;
            let z = u8::from(over);
            let _ = write!(out, "\x1b[{};{}H", at.1 + 1, at.0 + 1);
            let _ = write!(out, "\x1b_Ga=p,i={id},x={x},y={y},w={w},h={h},c={},r={},z={z},C=1,q=2\x1b\\", cells.0, cells.1);
        }
    }

    /// Takes every picture off the screen. The terminal goes on keeping
    /// the ones it was handed.
    pub fn lift(&self, out: &mut impl Write) {
        if self.ok {
            let _ = out.write_all(b"\x1b_Ga=d,d=a,q=2\x1b\\");
        }
    }

    /// Tells the terminal it need not keep a picture any longer.
    pub fn forget(&self, out: &mut impl Write, id: u32) {
        if self.ok {
            let _ = write!(out, "\x1b_Ga=d,d=I,i={id},q=2\x1b\\");
        }
    }

    /// For checking a terminal by hand: sends one picture and reports what
    /// the terminal said about it.
    pub fn probe(path: &Path) -> String {
        let mut g = Gfx::detect();
        let found = g.ok;
        let cell = g.cell();
        let mut said = String::new();
        if found && ratatui::crossterm::terminal::enable_raw_mode().is_ok() {
            g.ok = true;
            if let Some(data) = g.prepare(path, 30, 12, false) {
                let mut out = std::io::stdout();
                let _ = out.write_all(&data);
                let _ = out.write_all(b"\x1b[c");
                let _ = out.flush();
                said = String::from_utf8_lossy(&read_reply(1500)).replace('\x1b', "ESC");
                g.clear(&mut out);
                let _ = out.flush();
            } else {
                said = "could not read the picture".into();
            }
            let _ = ratatui::crossterm::terminal::disable_raw_mode();
        }
        format!("graphics={found} cell={cell:?} reply={said}")
    }
}
