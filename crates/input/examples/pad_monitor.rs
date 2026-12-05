//! Print connected controllers and their button/axis changes. Injects nothing.
//!
//! Run: `cargo run -p sofa-input --example pad_monitor` and press buttons; Ctrl+C to quit.
//! Works with the console window in the background too (SDL background events are enabled).

use std::time::Duration;

use sofa_input::buttons::edges;
use sofa_input::pads::{PadEvent, Pads};
use sofa_input::state::PadSnapshot;

/// Axis changes smaller than this are not printed.
const AXIS_STEP: f32 = 0.1;

fn main() {
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::INFO)
        .init();

    let mut pads = match Pads::open() {
        Ok(p) => p,
        Err(e) => {
            eprintln!("could not start SDL: {e}");
            std::process::exit(1);
        }
    };
    println!("Watching controllers (Ctrl+C to quit). Connect or press something...");

    // Last printed state per pad id.
    let mut shown: Vec<(u32, PadSnapshot)> = Vec::new();
    loop {
        for ev in pads.poll() {
            match ev {
                PadEvent::Connected { id, name } => println!("[{id}] connected: {name}"),
                PadEvent::Disconnected { id, name } => {
                    println!("[{id}] disconnected: {name}");
                    shown.retain(|(i, _)| *i != id);
                }
            }
        }
        for (id, name, cur) in pads.pads() {
            let idx = match shown.iter().position(|(i, _)| *i == id) {
                Some(i) => i,
                None => {
                    shown.push((id, PadSnapshot::default()));
                    shown.len() - 1
                }
            };
            let prev = &mut shown[idx].1;
            let e = edges(prev.buttons, cur.buttons);
            for b in e.pressed.iter() {
                println!("[{id}] {name}: {b:?} down");
            }
            for b in e.released.iter() {
                println!("[{id}] {name}: {b:?} up");
            }
            prev.buttons = cur.buttons;
            report_axis(id, "left stick", &mut prev.left, cur.left);
            report_axis(id, "right stick", &mut prev.right, cur.right);
            report_trigger(id, "left trigger", &mut prev.left_trigger, cur.left_trigger);
            report_trigger(
                id,
                "right trigger",
                &mut prev.right_trigger,
                cur.right_trigger,
            );
        }
        std::thread::sleep(Duration::from_millis(4));
    }
}

fn report_axis(id: u32, label: &str, shown: &mut (f32, f32), cur: (f32, f32)) {
    if (shown.0 - cur.0).abs() >= AXIS_STEP || (shown.1 - cur.1).abs() >= AXIS_STEP {
        println!("[{id}] {label}: x={:+.2} y={:+.2}", cur.0, cur.1);
        *shown = cur;
    }
}

fn report_trigger(id: u32, label: &str, shown: &mut f32, cur: f32) {
    if (*shown - cur).abs() >= AXIS_STEP {
        println!("[{id}] {label}: {cur:.2}");
        *shown = cur;
    }
}
