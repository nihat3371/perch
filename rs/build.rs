// Embeds the exe icon (build-time only, adds nothing at runtime)
fn main() {
    let mut res = winresource::WindowsResource::new();
    res.set_icon("../perch.ico");
    res.compile().expect("icon resource");
}
