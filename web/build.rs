fn main() {
    println!("cargo:rerun-if-changed=../assets/backdrift.ico");
    let mut resource = winresource::WindowsResource::new();
    resource.set_icon_with_id("../assets/backdrift.ico", "1");
    resource.compile().expect("could not embed the app icon");
}
