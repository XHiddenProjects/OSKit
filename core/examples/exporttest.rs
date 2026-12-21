use oskit_core::export::{export, Format};
fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let raw = std::path::Path::new(&a[1]);
    for f in Format::ALL {
        let out = std::path::PathBuf::from(format!("{}/disk.{}", a[2], f.ext()));
        export(raw, f, &out)?;
        println!("wrote {}", out.display());
    }
    Ok(())
}
