fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=assets/cfpick.ico");
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/cfpick.ico");
        res.set("FileDescription", env!("CARGO_PKG_DESCRIPTION"));
        if let Err(e) = res.compile() {
            println!("cargo:warning=无法嵌入 Windows 图标: {e}");
        }
    }
}
