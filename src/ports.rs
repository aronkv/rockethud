//! Find the game process and its local UDP ports (read-only OS queries, nothing is
//! done to the process itself).

use std::ffi::c_void;

use windows::Win32::Foundation::{CloseHandle, ERROR_INSUFFICIENT_BUFFER, NO_ERROR};
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedUdpTable, MIB_UDP6TABLE_OWNER_PID, MIB_UDPTABLE_OWNER_PID, UDP_TABLE_OWNER_PID,
};
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};

use crate::log;

pub const GAME_EXE: &str = "RocketLeague.exe";

/// Process ids of all running RocketLeague.exe processes (usually one).
pub fn game_pids() -> Vec<u32> {
    let mut pids = Vec::new();
    // SAFETY: plain Win32 calls; the snapshot handle is closed below and the entry
    // struct is initialised with its size as the API requires.
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            log::debug("CreateToolhelp32Snapshot failed");
            return pids;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut ok = Process32FirstW(snap, &mut entry).is_ok();
        while ok {
            let len = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
            if name.eq_ignore_ascii_case(GAME_EXE) {
                pids.push(entry.th32ProcessID);
            }
            ok = Process32NextW(snap, &mut entry).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    pids
}

/// Local UDP ports (IPv4 and IPv6 sockets) owned by the given processes, sorted, unique.
pub fn game_udp_ports(pids: &[u32]) -> Vec<u16> {
    let mut ports = Vec::new();
    match udp_table(AF_INET.0 as u32) {
        Ok(buf) => ports.extend(rows_v4(&buf, pids)),
        Err(code) => log::debug(&format!("GetExtendedUdpTable(IPv4) failed: error {code}")),
    }
    match udp_table(AF_INET6.0 as u32) {
        Ok(buf) => ports.extend(rows_v6(&buf, pids)),
        Err(code) => log::debug(&format!("GetExtendedUdpTable(IPv6) failed: error {code}")),
    }
    ports.sort_unstable();
    ports.dedup();
    ports
}

/// Fetch the raw UDP table. The buffer is a Vec<u64> so it is 8-byte aligned for the
/// table struct we cast it to.
fn udp_table(family: u32) -> Result<Vec<u64>, u32> {
    let mut size: u32 = 0;
    // The table can grow between the size query and the real call, so retry a few times.
    for _ in 0..5 {
        let mut buf = vec![0u64; (size as usize).div_ceil(8).max(1)];
        let byte_len = (buf.len() * 8) as u32;
        size = byte_len;
        // SAFETY: buf is valid for `size` bytes and outlives the call.
        let ret = unsafe {
            GetExtendedUdpTable(
                Some(buf.as_mut_ptr() as *mut c_void),
                &mut size,
                false,
                family,
                UDP_TABLE_OWNER_PID,
                0,
            )
        };
        if ret == NO_ERROR.0 {
            return Ok(buf);
        }
        if ret != ERROR_INSUFFICIENT_BUFFER.0 {
            return Err(ret);
        }
        // `size` now holds the needed size; loop again with a bigger buffer.
    }
    Err(ERROR_INSUFFICIENT_BUFFER.0)
}

/// The port is stored in network byte order in the low 16 bits of a u32.
fn port_from_dword(v: u32) -> u16 {
    u16::from_be(v as u16)
}

fn rows_v4(buf: &[u64], pids: &[u32]) -> Vec<u16> {
    // SAFETY: the API filled buf with a MIB_UDPTABLE_OWNER_PID header followed by
    // dwNumEntries rows (a C "flexible array member").
    unsafe {
        let table = &*(buf.as_ptr() as *const MIB_UDPTABLE_OWNER_PID);
        let rows = std::slice::from_raw_parts(table.table.as_ptr(), table.dwNumEntries as usize);
        rows.iter()
            .filter(|r| pids.contains(&r.dwOwningPid))
            .map(|r| port_from_dword(r.dwLocalPort))
            .collect()
    }
}

fn rows_v6(buf: &[u64], pids: &[u32]) -> Vec<u16> {
    // SAFETY: same layout rule as rows_v4, for the IPv6 table.
    unsafe {
        let table = &*(buf.as_ptr() as *const MIB_UDP6TABLE_OWNER_PID);
        let rows = std::slice::from_raw_parts(table.table.as_ptr(), table.dwNumEntries as usize);
        rows.iter()
            .filter(|r| pids.contains(&r.dwOwningPid))
            .map(|r| port_from_dword(r.dwLocalPort))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs a running Rocket League: `cargo test -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn finds_ports_of_running_game() {
        let pids = game_pids();
        let ports = game_udp_ports(&pids);
        println!("pids {pids:?} ports {ports:?}");
        assert!(!pids.is_empty() && !ports.is_empty());
    }
}
