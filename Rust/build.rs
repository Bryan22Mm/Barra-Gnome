//! Recursos del .exe: icono (el mismo dibujo que el de la bandeja, en el color de Windows de quien
//! compila) y datos de versión (Propiedades > Detalles). Los compila windres de MinGW. El manifiesto
//! lo pone el propio Rust (rutas largas, sin elevar) y winit activa el DPI por monitor.
//!
//! Autor: Bryan Magos

#[path = "src/icono.rs"]
mod icono;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

const SIZES: [usize; 7] = [16, 20, 24, 32, 48, 64, 256];

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/icono.rs");
    println!("cargo:rerun-if-env-changed=BARRA_ACENTO");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let ico = out.join("icono.ico");
    let data = ico_file(accent());
    fs::write(&ico, &data).expect("icono.ico");
    // copia junto al .exe (target/release/icono.ico) para el instalador
    if let Some(profile_dir) = out.ancestors().find(|p| p.parent().and_then(|b| b.file_name()) != Some("build".as_ref())
                                                       && p.file_name() == Some("build".as_ref())).and_then(Path::parent) {
        let _ = fs::write(profile_dir.join("icono.ico"), &data);
    }
    let rc = out.join("recursos.rc");
    fs::write(&rc, resource_script(&ico)).expect("recursos.rc");

    let obj = out.join("recursos.o");
    let windres = env::var("WINDRES").unwrap_or_else(|_| "windres".into());
    let status = Command::new(&windres)
        .args(["--codepage=65001", "-O", "coff", "-i"])
        .arg(&rc)
        .arg("-o")
        .arg(&obj)
        .status();
    match status {
        Ok(s) if s.success() => println!("cargo:rustc-link-arg-bins={}", obj.display()),
        _ => println!("cargo:warning=No se pudo ejecutar {windres}: el .exe queda sin icono ni datos de versión"),
    }
}

/// Color de acento de Windows (o BARRA_ACENTO=RRGGBB); el mismo valor por defecto que la barra.
fn accent() -> [u8; 3] {
    if let Ok(hex) = env::var("BARRA_ACENTO")
        && let Ok(v) = u32::from_str_radix(hex.trim_start_matches('#'), 16)
    {
        return [(v >> 16) as u8, (v >> 8) as u8, v as u8];
    }
    let c = Command::new("reg")
        .args(["query", r"HKCU\Software\Microsoft\Windows\DWM", "/v", "AccentColor"])
        .output()
        .ok()
        .and_then(|o| {
            let text = String::from_utf8_lossy(&o.stdout).to_string();
            let hex = text.split_whitespace().find(|w| w.starts_with("0x"))?.to_string();
            u32::from_str_radix(&hex[2..], 16).ok()
        })
        .unwrap_or(0xFFD47800); // AABBGGRR
    [c as u8, (c >> 8) as u8, (c >> 16) as u8]
}

/// .ico con varias medidas, cada una como mapa de bits de 32 bits con su máscara.
fn ico_file(accent: [u8; 3]) -> Vec<u8> {
    let images: Vec<Vec<u8>> = SIZES.iter().map(|&s| dib(s, &icono::app_icon_rgba(s, accent))).collect();
    let mut f = Vec::new();
    f.extend([0u16, 1, SIZES.len() as u16].iter().flat_map(|v| v.to_le_bytes()));
    let mut offset = 6 + 16 * SIZES.len();
    for (&s, img) in SIZES.iter().zip(&images) {
        let b = if s >= 256 { 0 } else { s as u8 };
        f.extend([b, b, 0, 0]);
        f.extend(1u16.to_le_bytes());
        f.extend(32u16.to_le_bytes());
        f.extend((img.len() as u32).to_le_bytes());
        f.extend((offset as u32).to_le_bytes());
        offset += img.len();
    }
    for img in images {
        f.extend(img);
    }
    f
}

fn dib(s: usize, rgba: &[u8]) -> Vec<u8> {
    let mask_row = s.div_ceil(32) * 4;
    let mut d = Vec::new();
    for v in [40u32, s as u32, 2 * s as u32] {
        d.extend(v.to_le_bytes());
    }
    d.extend(1u16.to_le_bytes());
    d.extend(32u16.to_le_bytes());
    d.extend(0u32.to_le_bytes());
    d.extend(((s * s * 4 + mask_row * s) as u32).to_le_bytes());
    d.extend([0u8; 16]);
    for y in (0..s).rev() {
        for p in rgba[y * s * 4..(y + 1) * s * 4].chunks(4) {
            d.extend([p[2], p[1], p[0], p[3]]);
        }
    }
    d.extend(vec![0u8; mask_row * s]);
    d
}

fn rc_path(p: &Path) -> String {
    p.display().to_string().replace('\\', "/")
}

fn resource_script(ico: &Path) -> String {
    let version = env::var("CARGO_PKG_VERSION").unwrap();
    let mut n: Vec<u16> = version.split('.').map(|p| p.parse().unwrap_or(0)).collect();
    n.resize(4, 0);
    let nums = format!("{},{},{},{}", n[0], n[1], n[2], n[3]);
    let author = "Bryan Magos";
    format!(
        r#"#pragma code_page(65001)
1 ICON "{ico}"
1 VERSIONINFO
FILEVERSION {nums}
PRODUCTVERSION {nums}
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "0C0A04B0"
    BEGIN
      VALUE "CompanyName", "{author}"
      VALUE "FileDescription", "Barra superior (hecha con Rust)"
      VALUE "ProductName", "Barra superior"
      VALUE "FileVersion", "{version}"
      VALUE "ProductVersion", "{version}"
      VALUE "LegalCopyright", "© 2026 {author}"
      VALUE "OriginalFilename", "BarraSuperior.exe"
      VALUE "InternalName", "barra_superior"
      VALUE "Comments", "Hecha con Rust (egui y el crate windows de Microsoft)"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x0C0A, 1200
  END
END
"#,
        ico = rc_path(ico)
    )
}
