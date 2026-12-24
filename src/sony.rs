//! PlayStation controllers (DualShock 4, DualSense) via Raw Input (read-only).
//!
//! These pads do not speak XInput. Windows can send every program a copy of their input
//! reports (WM_INPUT); the controller itself is never opened, so the game is not
//! affected and nothing is sent to the pad.

use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HANDLE, HWND, LPARAM};
use windows::Win32::UI::Input::{
    GetRawInputData, GetRawInputDeviceInfoW, GetRawInputDeviceList, HRAWINPUT, RAWINPUTDEVICE, RAWINPUTDEVICELIST,
    RAWINPUTHEADER, RID_DEVICE_INFO, RID_INPUT, RIDEV_INPUTSINK, RIDEV_REMOVE, RIDI_DEVICEINFO, RIM_TYPEHID,
    RegisterRawInputDevices,
};

use crate::log;
use crate::pad::{self, PadState};

const SCAN_EVERY: Duration = Duration::from_secs(2);
const SONY: u32 = 0x054C;
const HEADER: usize = std::mem::size_of::<RAWINPUTHEADER>();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Model {
    DualShock4,
    DualSense,
}

fn model(vendor: u32, product: u32) -> Option<Model> {
    match (vendor, product) {
        // two DualShock 4 versions and Sony's USB wireless adapter
        (SONY, 0x05C4 | 0x09CC | 0x0BA0) => Some(Model::DualShock4),
        // DualSense and DualSense Edge
        (SONY, 0x0CE6 | 0x0DF2) => Some(Model::DualSense),
        _ => None,
    }
}

/// Read one input report. The layout depends on the model and on the connection (USB, or
/// Bluetooth in its short or full form). None = another kind of report.
fn parse(model: Model, report: &[u8]) -> Option<PadState> {
    // Where the sticks (4 bytes), triggers (2 bytes) and buttons (3 bytes) start.
    let (sticks, triggers, buttons) = match (model, report.first()?, report.len()) {
        (Model::DualSense, 0x01, 64) => (1, 5, 8),    // USB
        (Model::DualSense, 0x31, _) => (2, 6, 9),     // Bluetooth, full
        (_, 0x01, _) => (1, 8, 5),                    // DualShock 4 USB, Bluetooth short form of both
        (Model::DualShock4, 0x11, _) => (3, 10, 7),   // Bluetooth, full
        _ => return None,
    };
    let sticks = report.get(sticks..sticks + 4)?;
    let triggers = report.get(triggers..triggers + 2)?;
    let raw = report.get(buttons..buttons + 3)?;

    // The D-pad is a direction number: 0 = up, then clockwise in 45 degree steps, 8 = released.
    let mut mask = match raw[0] & 0x0F {
        0 => pad::UP,
        1 => pad::UP | pad::RIGHT,
        2 => pad::RIGHT,
        3 => pad::RIGHT | pad::DOWN,
        4 => pad::DOWN,
        5 => pad::DOWN | pad::LEFT,
        6 => pad::LEFT,
        7 => pad::LEFT | pad::UP,
        _ => 0,
    };
    for (byte, bit, button) in [
        (0, 0x10, pad::X), // square
        (0, 0x20, pad::A), // cross
        (0, 0x40, pad::B), // circle
        (0, 0x80, pad::Y), // triangle
        (1, 0x01, pad::LB),
        (1, 0x02, pad::RB),
        (1, 0x10, pad::BACK), // Share / Create
        (1, 0x20, pad::START),
        (1, 0x40, pad::LS),
        (1, 0x80, pad::RS),
        (2, 0x01, pad::GUIDE),
        (2, 0x02, pad::TOUCHPAD),
    ] {
        if raw[byte] & bit != 0 {
            mask |= button;
        }
    }
    // 0..=255 with 128 in the middle -> -32768..=32767; the pad's y axis points down.
    let axis = |v: u8| (i32::from(v) * 257 - 32768) as i16;
    let flipped = |v: u8| axis(255 - v);
    Some(PadState {
        buttons: mask,
        lt: triggers[0],
        rt: triggers[1],
        left: (axis(sticks[0]), flipped(sticks[1])),
        right: (axis(sticks[2]), flipped(sticks[3])),
    })
}

/// Listens to the connected PlayStation controllers.
#[derive(Default)]
pub struct SonyWatch {
    /// Raw Input handles of the connected PlayStation pads.
    devices: Vec<(isize, Model)>,
    scanned: Option<Instant>,
    listening: bool,
    state: Option<PadState>,
}

impl SonyWatch {
    /// The latest input, while a PlayStation pad is connected.
    pub fn state(&self) -> Option<PadState> {
        self.state
    }

    /// Look for pads every 2 seconds. Input is only requested while one is connected, so
    /// other controllers do not wake us up for nothing.
    pub fn update(&mut self, hwnd: HWND, wanted: bool) {
        if !wanted {
            self.devices.clear();
            self.scanned = None;
        } else if self.scanned.is_none_or(|t| t.elapsed() >= SCAN_EVERY) {
            self.scanned = Some(Instant::now());
            let devices = connected();
            if devices != self.devices {
                log::debug(&format!("PlayStation controllers connected: {devices:?}"));
                self.state = None;
            }
            self.devices = devices;
        }
        let listen = !self.devices.is_empty();
        if listen != self.listening {
            match request_input(hwnd, listen) {
                Ok(()) => self.listening = listen,
                Err(e) => log::debug(&format!("RegisterRawInputDevices({listen}) failed: {e}")),
            }
        }
        if !listen {
            self.state = None;
        }
    }

    /// Handle WM_INPUT.
    pub fn on_input(&mut self, lparam: LPARAM) {
        // The longest report (DualShock 4, Bluetooth) has 547 bytes. u64: the header needs
        // 8-byte alignment.
        let mut buf = [0u64; 128];
        let mut size = std::mem::size_of_val(&buf) as u32;
        // SAFETY: the buffer's size is passed along; u32::MAX means an error.
        let len = unsafe {
            GetRawInputData(HRAWINPUT(lparam.0 as *mut _), RID_INPUT, Some(buf.as_mut_ptr().cast()), &mut size, HEADER as u32)
        } as usize;
        if len < HEADER + 8 || len > std::mem::size_of_val(&buf) {
            return;
        }
        // SAFETY: `len` bytes were written, which is at least a header; the buffer is aligned.
        let (header, bytes) = unsafe {
            (*buf.as_ptr().cast::<RAWINPUTHEADER>(), std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), len))
        };
        let Some(&(_, model)) = self.devices.iter().find(|(h, _)| *h == header.hDevice.0 as isize) else { return };
        // After the header: report size, number of reports, then the reports.
        let number = |at: usize| u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]) as usize;
        let (report_len, count) = (number(HEADER), number(HEADER + 4));
        if report_len == 0 {
            return;
        }
        for report in bytes[HEADER + 8..].chunks_exact(report_len).take(count) {
            if let Some(state) = parse(model, report) {
                self.state = Some(state);
            }
        }
    }
}

/// Start (or stop) receiving WM_INPUT for gamepads, also while the game is in front.
fn request_input(hwnd: HWND, on: bool) -> windows::core::Result<()> {
    let device = RAWINPUTDEVICE {
        usUsagePage: 0x01, // generic desktop
        usUsage: 0x05,     // gamepad
        dwFlags: if on { RIDEV_INPUTSINK } else { RIDEV_REMOVE },
        hwndTarget: if on { hwnd } else { HWND::default() },
    };
    // SAFETY: one fully initialised struct with its size.
    unsafe { RegisterRawInputDevices(&[device], std::mem::size_of::<RAWINPUTDEVICE>() as u32) }
}

fn connected() -> Vec<(isize, Model)> {
    let entry = std::mem::size_of::<RAWINPUTDEVICELIST>() as u32;
    let mut count = 0u32;
    // SAFETY: the first call only asks for the number of devices.
    unsafe { GetRawInputDeviceList(None, &mut count, entry) };
    let mut list = vec![RAWINPUTDEVICELIST::default(); count as usize];
    // SAFETY: room for `count` entries. If a device was added in between, this fails
    // (u32::MAX) and the next scan finds it.
    let n = unsafe { GetRawInputDeviceList(Some(list.as_mut_ptr()), &mut count, entry) };
    list.truncate(if n == u32::MAX { 0 } else { n as usize });
    list.iter()
        .filter(|d| d.dwType == RIM_TYPEHID)
        .filter_map(|d| {
            let (vendor, product) = ids(d.hDevice)?;
            Some((d.hDevice.0 as isize, model(vendor, product)?))
        })
        .collect()
}

fn ids(device: HANDLE) -> Option<(u32, u32)> {
    let mut size = std::mem::size_of::<RID_DEVICE_INFO>() as u32;
    let mut info = RID_DEVICE_INFO { cbSize: size, ..Default::default() };
    // SAFETY: a local struct with its size; the union holds HID data for HID devices.
    unsafe {
        let n = GetRawInputDeviceInfoW(device, RIDI_DEVICEINFO, Some((&raw mut info).cast()), &mut size);
        (n != u32::MAX && n != 0).then_some((info.Anonymous.hid.dwVendorId, info.Anonymous.hid.dwProductId))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A report with cross + R1 pressed, D-pad up-right, R2 at 200, left stick fully
    /// right and up, right stick in the middle.
    fn report(id: u8, len: usize, sticks: usize, triggers: usize, buttons: usize) -> Vec<u8> {
        let mut r = vec![0u8; len];
        r[0] = id;
        r[sticks..sticks + 4].copy_from_slice(&[255, 0, 128, 128]);
        r[triggers..triggers + 2].copy_from_slice(&[0, 200]);
        r[buttons..buttons + 3].copy_from_slice(&[0x21, 0x02, 0x02]);
        r
    }

    #[test]
    fn every_report_layout() {
        for (model, r) in [
            (Model::DualShock4, report(0x01, 64, 1, 8, 5)),    // USB
            (Model::DualShock4, report(0x11, 547, 3, 10, 7)),  // Bluetooth, full
            (Model::DualShock4, report(0x01, 547, 1, 8, 5)),   // Bluetooth, short
            (Model::DualSense, report(0x01, 64, 1, 5, 8)),     // USB
            (Model::DualSense, report(0x31, 78, 2, 6, 9)),     // Bluetooth, full
            (Model::DualSense, report(0x01, 78, 1, 8, 5)),     // Bluetooth, short
        ] {
            let what = format!("{model:?} {:#x} {}", r[0], r.len());
            let s = parse(model, &r).expect(&what);
            assert_eq!(s.buttons, pad::A | pad::RB | pad::UP | pad::RIGHT | pad::TOUCHPAD, "{what}");
            assert_eq!((s.lt, s.rt), (0, 200), "{what}");
            assert_eq!(s.left, (i16::MAX, i16::MAX), "{what}"); // y points up
            assert!(s.right.0.abs() < 300 && s.right.1.abs() < 300, "{what}");
        }
    }

    #[test]
    fn released_and_unknown_reports() {
        let mut r = vec![0u8; 64];
        r[0] = 0x01;
        r[5] = 8; // D-pad released
        assert_eq!(parse(Model::DualShock4, &r).unwrap().buttons, 0);
        assert!(parse(Model::DualShock4, &[0x05; 41]).is_none());
        assert!(parse(Model::DualSense, &[0x31, 0, 0]).is_none()); // cut off
        assert!(parse(Model::DualSense, &[]).is_none());
    }

    #[test]
    fn models() {
        assert_eq!(model(0x054C, 0x09CC), Some(Model::DualShock4));
        assert_eq!(model(0x054C, 0x0CE6), Some(Model::DualSense));
        assert_eq!(model(0x045E, 0x02FF), None);
    }
}
