fn main() {
    println!("cargo:rerun-if-changed=client.ico");
    winresource::WindowsResource::new()
        .set_icon("client.ico")
        .set("ProductName", "Immich Expander")
        .set("FileDescription", "Immich Expander desktop encoder")
        .compile()
        .expect("Windows resource compiler");
}
