//! Manual test against a real Samsung TV.
//!
//! ```text
//! cargo run -p sofa-tv --example samsung -- <ip> <mac> <info|state|pair|on|off> [token]
//! ```
//!
//! * `info`  – print `/api/v2/` device info (nothing when the TV is silent).
//! * `state` – print On / Standby / Unreachable.
//! * `pair`  – connect so the TV shows the Allow prompt (30 s to accept);
//!   prints the token if the TV issued one.
//! * `on`    – Wake-on-LAN (to the broadcast of `<ip>`'s subnet) or KEY_POWER from standby.
//! * `off`   – KEY_POWER, only if the TV is On.
//!
//! A token issued during any command is printed so it can be passed next time.

use std::net::Ipv4Addr;
use std::process::ExitCode;

use sofa_tv::{MacAddr, SamsungTv, wol};

const USAGE: &str = "usage: samsung <ip> <mac> <info|state|pair|on|off> [token]\n  e.g. samsung 192.168.1.50 AA:BB:CC:DD:EE:FF state";

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(ip), Some(mac), Some(cmd)) = (args.first(), args.get(1), args.get(2)) else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let ip: Ipv4Addr = match ip.parse() {
        Ok(ip) => ip,
        Err(e) => {
            eprintln!("bad ip {ip:?}: {e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let mac: MacAddr = match mac.parse() {
        Ok(mac) => mac,
        Err(e) => {
            eprintln!("{e}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let saved_token = args.get(3).cloned();
    let mut tv = SamsungTv::new(ip, mac).with_token(saved_token.clone());

    let result = match cmd.as_str() {
        "info" => tv.info().await.map(|info| match info {
            Some(info) => {
                println!("{info:#?}");
                println!("model year: {:?}", info.model_year());
                println!("reported PowerState: {:?}", info.reported_power_state());
            }
            None => {
                println!("no answer from http://{ip}:8001/api/v2/ (off, deep standby or wrong IP)")
            }
        }),
        "state" => {
            println!("{:?}", tv.power_state().await);
            Ok(())
        }
        "pair" => {
            println!("Connecting; accept the prompt on the TV within 30 s...");
            tv.pair().await.map(|token| match token {
                Some(t) => println!("paired, token issued: {t}"),
                None => println!("paired, no token issued (normal on 2016-2017 / port 8001)"),
            })
        }
        "on" => {
            let targets = wol::targets_for(ip);
            println!("power on (WOL to {targets:?} if needed, waits up to 20 s)...");
            tv.power_on(&targets).await.map(|done| {
                println!("{}", if done { "turned on" } else { "was already on" });
            })
        }
        "off" => tv.power_off().await.map(|done| {
            println!(
                "{}",
                if done {
                    "KEY_POWER sent"
                } else {
                    "not On, nothing sent"
                }
            );
        }),
        other => {
            eprintln!("unknown command {other:?}\n{USAGE}");
            return ExitCode::from(2);
        }
    };

    if tv.token() != saved_token.as_deref()
        && let Some(token) = tv.token()
    {
        println!("token: {token}  (pass it as the 4th argument next time)");
    }
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
