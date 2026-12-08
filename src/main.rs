#![forbid(unsafe_code)]
// SPDX-License-Identifier: GPL-3.0-or-later
//! sigmaos-install-wizard — installer preflight CLI.
//!
//! Usage:
//!   sigmaos-install-wizard preflight <target> [min-free-gib]
//!   sigmaos-install-wizard config <hostname> <locale> <keymap> <tz> <user>
//!
//! Exit 0 = ready (no blockers), 1 = blockers, 2 = usage.

use installation_wizard as lib;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 {
        eprintln!("usage: sigmaos-install-wizard <preflight|config> ...");
        return ExitCode::from(2);
    }
    match args[1].as_str() {
        "preflight" => {
            let Some(target) = args.get(2) else {
                eprintln!("usage: sigmaos-install-wizard preflight <target> [min-free-gib]");
                return ExitCode::from(2);
            };
            let min_gib: u64 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(8);
            let r = lib::preflight(target, min_gib);
            for c in &r.checks {
                println!("{:<5} {:<14} {}", c.level.label(), c.name, c.detail);
            }
            println!(
                "summary: {} blocker(s), {} warning(s) — {}",
                r.blockers(),
                r.warnings(),
                if r.ready() { "READY" } else { "NOT READY" }
            );
            if r.ready() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        "config" => {
            if args.len() < 7 {
                eprintln!(
                    "usage: sigmaos-install-wizard config <hostname> <locale> <keymap> <tz> <user>"
                );
                return ExitCode::from(2);
            }
            match lib::config_fragment(&args[2], &args[3], &args[4], &args[5], &args[6]) {
                Ok(frag) => {
                    print!("{frag}");
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("error: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        _ => {
            eprintln!("usage: sigmaos-install-wizard <preflight|config> ...");
            ExitCode::from(2)
        }
    }
}
