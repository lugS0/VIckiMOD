//! `vickimod_coop_server.exe` — FiveM-inspired lightweight Co-Op world coordinator.

#![cfg_attr(not(test), allow(dead_code))]

mod coordinator;

use std::net::UdpSocket;
use std::path::PathBuf;
use std::time::Duration;

use vickimod_sdk::coop::{HostProtagonistChoice, InviteTicket, ModParityDigest};

use crate::coordinator::CoopCoordinator;

fn main() -> Result<(), String> {
    let mut bind_addr = "127.0.0.1:29600".to_owned();
    let mut save_slot = "COOP_SARC0000".to_owned();
    let mut host_choice = HostProtagonistChoice::Lucia;
    let mut post_campaign = false;
    let mut print_ticket = false;
    let mut dry_run = false;

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--bind" => {
                if let Some(v) = args.next() {
                    bind_addr = v;
                }
            }
            "--save-slot" => {
                if let Some(v) = args.next() {
                    save_slot = v;
                }
            }
            "--host-actor" => {
                if let Some(v) = args.next() {
                    host_choice = if v.eq_ignore_ascii_case("jason") {
                        HostProtagonistChoice::Jason
                    } else {
                        HostProtagonistChoice::Lucia
                    };
                }
            }
            "--post-campaign" => post_campaign = true,
            "--print-ticket" => print_ticket = true,
            "--dry-run" => dry_run = true,
            _ => {}
        }
    }

    let session_key = [0x5Au8; 32];
    let parity = ModParityDigest {
        game_build: "1.0.2.1".to_owned(),
        core_abi_version: vickimod_sdk::abi::VICKIMOD_CORE_ABI_VERSION,
        active_plugins: vec![
            "vickimod_interiors".into(),
            "vickimod_properties".into(),
            "vickimod_robberies".into(),
            "vickimod_activities".into(),
            "vickimod_coop".into(),
        ],
        catalog_blake3_hex: "00".repeat(32),
    };

    if print_ticket {
        let ticket = InviteTicket {
            endpoint: bind_addr.clone(),
            session_key_hex: session_key.iter().map(|b| format!("{b:02x}")).collect(),
            parity_digest_hex: parity.catalog_blake3_hex.clone(),
            host_choice,
        };
        println!("{}", ticket.encode()?);
        if dry_run {
            return Ok(());
        }
    }

    let saves_dir = PathBuf::from("mods/vickimod/saves");
    let mut coord = CoopCoordinator::new(
        session_key,
        parity,
        host_choice,
        post_campaign,
        &save_slot,
        saves_dir,
    );

    let sock = UdpSocket::bind(&bind_addr).map_err(|e| format!("bind {bind_addr}: {e}"))?;
    let _ = sock.set_read_timeout(Some(Duration::from_millis(250)));
    println!(
        "vickimod_coop_server listening on {bind_addr} (slot={}, max_slots={})",
        coord.dedicated_coop_slot,
        coord.max_slots()
    );

    let mut buf = [0u8; 65_536];
    loop {
        match sock.recv_from(&mut buf) {
            Ok((len, src)) => {
                let src_str = src.to_string();
                let replies = coord.handle_datagram(&src_str, &buf[..len]);
                for (dest, frame) in replies {
                    let _ = sock.send_to(&frame, dest);
                }
            }
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut => {}
            Err(e) => return Err(format!("recv_from error: {e}")),
        }
    }
}
