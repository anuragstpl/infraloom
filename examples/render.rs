//! Render every template to PNG: `cargo run --example render -- out/ [dark]`
use infraloom::{export, icons::Packs, scene::Theme, templates};
fn main() {
    let dir = std::env::args().nth(1).unwrap_or("out".into());
    let theme = if std::env::args().any(|a| a == "dark") { Theme::dark() } else { Theme::light() };
    std::fs::create_dir_all(&dir).unwrap();
    let packs = Packs::bundled();
    for k in infraloom::catalog::all().iter().filter(|k| ["aws", "azure", "k8s"].contains(&k.library) && packs.key_for(k.id).is_none()) {
        println!("no vendor icon: {} ({})", k.id, k.name);
    }
    for (i, t) in templates::all().enumerate() {
        let p = t.page();
        std::fs::write(format!("{dir}/{:02}.png", i + 1), export::png(&p, theme, &packs, true, 1.0).unwrap()).unwrap();
        println!("{:02} {} ({} components)", i + 1, t.name, p.nodes.len());
    }
}
