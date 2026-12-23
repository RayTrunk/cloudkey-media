fn main() {
    #[cfg(feature = "ui")]
    slint_build::compile("ui/home.slint").expect("ui/home.slint does not compile");
}
