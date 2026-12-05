//! Print what a library scan finds on this machine: `cargo run -p sofa-core --example scan`.

fn main() {
    let report = sofa_core::library::scan_all();
    for game in &report.games {
        println!("{:?}\t{}\t{:?}", game.source, game.title, game.launch);
    }
    for error in &report.errors {
        eprintln!("error: {error}");
    }
    println!("complete: {:?}", report.complete);
}
