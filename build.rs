include!("src/icon.rs");

fn main() {
    println!("cargo:rerun-if-changed=src/icon.rs");
    println!("cargo:rerun-if-changed=assets/twemoji");
    // embed Twemoji PNGs (CC-BY 4.0) as a sorted (codepoints, bytes) table
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets").join("twemoji");
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .map(|d| d.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| n.ends_with(".png")).collect())
        .unwrap_or_default();
    names.sort_by(|a, b| a.trim_end_matches(".png").cmp(b.trim_end_matches(".png")));
    let mut code = String::from("pub static TWEMOJI: &[(&str, &[u8])] = &[\n");
    for n in &names {
        let p = dir.join(n).to_string_lossy().replace('\\', "/");
        code.push_str(&format!("    ({:?}, include_bytes!({:?})),\n", n.trim_end_matches(".png"), p));
    }
    code.push_str("];\n");
    std::fs::write(std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("twemoji.rs"), code).unwrap();
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("app.ico");
    let mut dir = ico::IconDir::new(ico::ResourceType::Icon);
    for size in [16u32, 24, 32, 48, 64, 128, 256] {
        let img = ico::IconImage::from_rgba_data(size, size, icon_rgba(size));
        dir.add_entry(ico::IconDirEntry::encode(&img).unwrap());
    }
    dir.write(std::fs::File::create(&out).unwrap()).unwrap();
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon(out.to_str().unwrap());
        res.set("FileDescription", "diskurt");
        res.set("ProductName", "diskurt");
        if let Err(e) = res.compile() {
            println!("cargo:warning=icon resource not embedded: {e}");
        }
    }
}
