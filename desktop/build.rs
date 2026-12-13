fn main() {
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/aura.ico");
        res.set("ProductName", "Aura");
        res.set("FileDescription", "Aura music player");
        if let Err(e) = res.compile() {
            println!("cargo:warning=couldn't embed the icon: {e}");
        }
    }
    println!("cargo:rerun-if-changed=assets/aura.ico");
}
