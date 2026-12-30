//! Wire protocol (`iced-embed-v1`):
//! - Host -> Plugin (`stdin`): 1 UTF-8 JSON line (`HostEvent`) per event.
//! - Plugin -> Host (`stdout`): 16-byte framed binary packets (`QAEM` magic):
//!   `[magic: 4B][kind: u8][flags: u8][reserved: u16 LE][payload_len: u32 LE][seq: u32 LE]`
//!   - `kind = 1` (Frame): `[width: u32 LE][height: u32 LE][scale_x100: u32 LE][cursor: u8][needs_tick: u8][pad: u16][raw RGBA bytes]`
//!   - `kind = 2` (Control): UTF-8 JSON (`PluginControl`)

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};

pub const EMBED_PROTOCOL_V1: &str = "iced-embed-v1";
pub const PACKET_MAGIC: [u8; 4] = *b"QAEM";
pub const PACKET_KIND_FRAME: u8 = 1;
pub const PACKET_KIND_CONTROL: u8 = 2;
pub const FRAME_META_LEN: usize = 16;
/// Safety ceiling on a single RGBA frame payload (~64 MiB covers 4K+ at high DPI).
pub const MAX_PACKET_PAYLOAD: usize = 64 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[repr(u8)]
pub enum EmbeddedCursor {
    #[default]
    Idle = 0,
    Pointer = 1,
    Text = 2,
    Grab = 3,
    Grabbing = 4,
    Crosshair = 5,
    ResizingHorizontal = 6,
    ResizingVertical = 7,
    NotAllowed = 8,
}

impl EmbeddedCursor {
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Pointer,
            2 => Self::Text,
            3 => Self::Grab,
            4 => Self::Grabbing,
            5 => Self::Crosshair,
            6 => Self::ResizingHorizontal,
            7 => Self::ResizingVertical,
            8 => Self::NotAllowed,
            _ => Self::Idle,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum HostEvent {
    Init {
        width: f32,
        height: f32,
        scale: f32,
        theme: String,
        #[serde(default)]
        kernel_url: Option<String>,
        #[serde(default)]
        workspace: Option<String>,
        #[serde(default)]
        file: Option<String>,
    },
    Resize {
        width: f32,
        height: f32,
        scale: f32,
    },
    Theme {
        name: String,
    },
    PointerMove {
        x: f32,
        y: f32,
    },
    PointerDown {
        button: String,
        x: f32,
        y: f32,
    },
    PointerUp {
        button: String,
        x: f32,
        y: f32,
    },
    PointerLeave,
    Scroll {
        dx: f32,
        dy: f32,
    },
    KeyDown {
        key: String,
        #[serde(default)]
        text: Option<String>,
        #[serde(default)]
        shift: bool,
        #[serde(default)]
        ctrl: bool,
        #[serde(default)]
        alt: bool,
        #[serde(default)]
        logo: bool,
    },
    KeyUp {
        key: String,
        #[serde(default)]
        shift: bool,
        #[serde(default)]
        ctrl: bool,
        #[serde(default)]
        alt: bool,
        #[serde(default)]
        logo: bool,
    },
    TextInput {
        text: String,
    },
    ClipboardPaste {
        text: String,
    },
    Tick,
    Shutdown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum PluginControl {
    Ready {
        title: String,
    },
    Context {
        badge: String,
        title: String,
        summary: String,
    },
    ClipboardCopy {
        text: String,
    },
    Toast {
        message: String,
        #[serde(default)]
        is_error: bool,
    },
    OpenUrl {
        url: String,
    },
}

#[derive(Debug, Clone)]
pub struct EmbeddedFrame {
    pub seq: u32,
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    pub cursor: EmbeddedCursor,
    pub needs_tick: bool,
    pub rgba: Vec<u8>,
}

#[derive(Debug, Clone)]
pub enum PluginPacket {
    Frame(EmbeddedFrame),
    Control(PluginControl),
}

pub fn write_frame_packet<W: Write>(writer: &mut W, frame: &EmbeddedFrame) -> Result<()> {
    let expected = (frame.width as usize)
        .checked_mul(frame.height as usize)
        .and_then(|n| n.checked_mul(4))
        .context("frame dimensions overflow")?;
    ensure!(
        frame.rgba.len() == expected,
        "frame rgba length {} != {}x{}x4 ({})",
        frame.rgba.len(),
        frame.width,
        frame.height,
        expected
    );
    let payload_len = FRAME_META_LEN + frame.rgba.len();
    ensure!(
        payload_len <= MAX_PACKET_PAYLOAD,
        "frame payload {} exceeds max {}",
        payload_len,
        MAX_PACKET_PAYLOAD
    );

    let mut hdr = [0u8; 16];
    hdr[0..4].copy_from_slice(&PACKET_MAGIC);
    hdr[4] = PACKET_KIND_FRAME;
    hdr[8..12].copy_from_slice(&(payload_len as u32).to_le_bytes());
    hdr[12..16].copy_from_slice(&frame.seq.to_le_bytes());

    let mut meta = [0u8; FRAME_META_LEN];
    meta[0..4].copy_from_slice(&frame.width.to_le_bytes());
    meta[4..8].copy_from_slice(&frame.height.to_le_bytes());
    let scale_x100 = (frame.scale * 100.0).round().clamp(50.0, 400.0) as u32;
    meta[8..12].copy_from_slice(&scale_x100.to_le_bytes());
    meta[12] = frame.cursor as u8;
    meta[13] = u8::from(frame.needs_tick);

    writer.write_all(&hdr)?;
    writer.write_all(&meta)?;
    writer.write_all(&frame.rgba)?;
    writer.flush()?;
    Ok(())
}

pub fn write_control_packet<W: Write>(
    writer: &mut W,
    seq: u32,
    control: &PluginControl,
) -> Result<()> {
    let payload = serde_json::to_vec(control)?;
    ensure!(
        payload.len() <= MAX_PACKET_PAYLOAD,
        "control payload too large"
    );
    let mut hdr = [0u8; 16];
    hdr[0..4].copy_from_slice(&PACKET_MAGIC);
    hdr[4] = PACKET_KIND_CONTROL;
    hdr[8..12].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    hdr[12..16].copy_from_slice(&seq.to_le_bytes());

    writer.write_all(&hdr)?;
    writer.write_all(&payload)?;
    writer.flush()?;
    Ok(())
}

pub fn read_packet<R: Read>(reader: &mut R) -> Result<Option<PluginPacket>> {
    let mut hdr = [0u8; 16];
    let mut read_total = 0usize;
    while read_total < hdr.len() {
        match reader.read(&mut hdr[read_total..]) {
            Ok(0) => {
                if read_total == 0 {
                    return Ok(None);
                }
                bail!("unexpected EOF while reading QAEM packet header");
            }
            Ok(n) => read_total += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e.into()),
        }
    }
    ensure!(
        hdr[0..4] == PACKET_MAGIC,
        "invalid QAEM packet magic: {:?}",
        &hdr[0..4]
    );
    let kind = hdr[4];
    let payload_len = u32::from_le_bytes([hdr[8], hdr[9], hdr[10], hdr[11]]) as usize;
    let seq = u32::from_le_bytes([hdr[12], hdr[13], hdr[14], hdr[15]]);
    ensure!(
        payload_len <= MAX_PACKET_PAYLOAD,
        "QAEM payload {} exceeds limit",
        payload_len
    );

    let mut payload = vec![0u8; payload_len];
    reader.read_exact(&mut payload)?;

    match kind {
        PACKET_KIND_FRAME => {
            ensure!(payload.len() >= FRAME_META_LEN, "truncated frame meta");
            let width = u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]);
            let height = u32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]);
            let scale_x100 = u32::from_le_bytes([payload[8], payload[9], payload[10], payload[11]]);
            let cursor = EmbeddedCursor::from_u8(payload[12]);
            let needs_tick = payload[13] != 0;
            let rgba = payload.split_off(FRAME_META_LEN);
            let expected = (width as usize)
                .checked_mul(height as usize)
                .and_then(|n| n.checked_mul(4))
                .context("frame dimensions overflow")?;
            ensure!(rgba.len() == expected, "corrupt frame RGBA byte count");
            Ok(Some(PluginPacket::Frame(EmbeddedFrame {
                seq,
                width,
                height,
                scale: (scale_x100 as f32 / 100.0).clamp(0.5, 4.0),
                cursor,
                needs_tick,
                rgba,
            })))
        }
        PACKET_KIND_CONTROL => {
            let ctrl: PluginControl = serde_json::from_slice(&payload)?;
            Ok(Some(PluginPacket::Control(ctrl)))
        }
        other => bail!("unknown QAEM packet kind {other}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn round_trip_frame_and_control_packets() {
        let mut wire = Vec::new();
        let frame = EmbeddedFrame {
            seq: 7,
            width: 2,
            height: 2,
            scale: 1.25,
            cursor: EmbeddedCursor::Pointer,
            needs_tick: true,
            rgba: vec![255u8; 16],
        };
        write_frame_packet(&mut wire, &frame).unwrap();
        write_control_packet(
            &mut wire,
            8,
            &PluginControl::Context {
                badge: "SamplePlugin".into(),
                title: "Active Workspace".into(),
                summary: "Connected and healthy".into(),
            },
        )
        .unwrap();

        let mut cur = Cursor::new(wire);
        let p1 = read_packet(&mut cur).unwrap().unwrap();
        match p1 {
            PluginPacket::Frame(f) => {
                assert_eq!(f.seq, 7);
                assert_eq!((f.width, f.height), (2, 2));
                assert!((f.scale - 1.25).abs() < 0.01);
                assert_eq!(f.cursor, EmbeddedCursor::Pointer);
                assert!(f.needs_tick);
                assert_eq!(f.rgba.len(), 16);
            }
            _ => panic!("expected frame"),
        }
        let p2 = read_packet(&mut cur).unwrap().unwrap();
        match p2 {
            PluginPacket::Control(PluginControl::Context { badge, .. }) => {
                assert_eq!(badge, "SamplePlugin");
            }
            _ => panic!("expected control"),
        }
        assert!(read_packet(&mut cur).unwrap().is_none());
    }
}
