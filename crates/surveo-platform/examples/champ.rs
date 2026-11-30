//! Essai de la lecture du champ qui a le focus (IMPL.md, 5.3) : affiche
//! chaque seconde le champ modifiable qui a le focus, pendant N secondes.
//! `cargo run -p surveo-platform --example champ -- 30 /tmp/marqueur`

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("debug")).init();
    let args: Vec<String> = std::env::args().collect();
    let secs: u64 = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(20);
    let marker = std::path::PathBuf::from(args.get(2).cloned().unwrap_or_else(|| "accessibilite-a-retablir".into()));
    let typing = match surveo_platform::typing::Typing::start(&marker) {
        Ok(t) => t,
        Err(e) => return eprintln!("lecture impossible : {e}"),
    };
    println!("marqueur posé : {}", marker.exists());
    for _ in 0..secs {
        std::thread::sleep(std::time::Duration::from_secs(1));
        match typing.focused() {
            Some(f) => println!("champ {} : {:?}", f.key, f.text),
            None => println!("aucun champ modifiable"),
        }
    }
    drop(typing);
    println!("marqueur après : {}", marker.exists());
}
