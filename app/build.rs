// Gives oskit.exe its icon, name and version in Windows Explorer and the taskbar.
fn main() {
    println!("cargo:rerun-if-changed=../packaging/icons/oskit.ico");
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../packaging/icons/oskit.ico");
        res.set("ProductName", "OSKit");
        res.set("FileDescription", "OSKit - build your own operating system");
        res.set("CompanyName", "XHiddenProjects");
        if let Err(e) = res.compile() {
            // A missing resource compiler must not stop the build; the app just has no file icon.
            println!("cargo:warning=could not embed the Windows icon: {e}");
        }
    }
}
