use std::process::Command;
fn main() {
    let mac = std::env::var("CARGO_CFG_TARGET_OS").unwrap() == "macos";
    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap();
    println!("cargo:rerun-if-changed=forms.h");
    println!("cargo:rerun-if-changed=classic.h");
    let file = if mac { "panel.m" } else { "panel.c" };
    println!("cargo:rerun-if-changed={file}");
    let obj = format!("{}/panel.o", std::env::var("OUT_DIR").unwrap());
    println!("cargo:rustc-link-arg={obj}");
    let mut cmd = if mac {
        let mut c = Command::new("clang");
        c.args([
            "-fobjc-arc",
            "-arch",
            if arch == "aarch64" { "arm64" } else { "x86_64" },
        ]);
        println!("cargo:rustc-link-lib=framework=Cocoa");
        println!("cargo:rustc-link-lib=framework=ApplicationServices");
        println!("cargo:rustc-link-lib=objc");
        c
    } else {
        let mut c = Command::new(format!("{arch}-linux-gnu-gcc"));
        c.arg("-fstack-protector-strong");
        // Rust places panel.o after its system libraries. Revisit the libc
        // linker script here for the ARM64 stack guard supplied by ld.so.
        println!("cargo:rustc-link-arg=-lc");
        let flags = Command::new("pkg-config")
            .args(["--cflags", "gtk+-3.0"])
            .output()
            .unwrap();
        assert!(flags.status.success(), "Install libgtk-3-dev");
        for flag in String::from_utf8(flags.stdout).unwrap().split_whitespace() {
            if !flag.ends_with("-linux-gnu") || flag.contains(&arch) {
                c.arg(flag);
            }
        }
        for lib in [
            "gtk-3",
            "atk-1.0",
            "gobject-2.0",
            "glib-2.0",
            "gdk_pixbuf-2.0",
            "cairo",
        ] {
            println!(
                "cargo:rustc-link-arg=-l:lib{lib}.so.{}",
                if lib == "cairo" { 2 } else { 0 }
            );
        }
        c
    };
    assert!(
        cmd.args(["-Os", "-c", file, "-o", &obj])
            .status()
            .unwrap()
            .success()
    );
}
