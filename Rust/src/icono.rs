//! Dibujo del icono de la aplicación. Sin dependencias: lo usan la barra (icono de la bandeja)
//! y build.rs (icono del .exe).
//!
//! Autor: Bryan Magos

/// Icono de la aplicación: un escritorio con su barra y su dock, en el color de Windows.
pub fn app_icon_rgba(s: usize, accent: [u8; 3]) -> Vec<u8> {
    let lum = (0.299 * accent[0] as f32 + 0.587 * accent[1] as f32 + 0.114 * accent[2] as f32) / 255.0;
    let on = if lum > 0.6 { [0u8; 3] } else { [255u8; 3] };
    let sf = s as f32;
    // (x, y, ancho, alto, radio) en fracciones del tamaño, color, opacidad
    let shapes = [
        ([0.0, 0.0, 1.0, 1.0, 0.22], accent, 1.0),
        ([0.16, 0.18, 0.68, 0.16, 0.05], on, 1.0),
        ([0.16, 0.42, 0.18, 0.4, 0.05], on, 1.0),
        ([0.42, 0.42, 0.42, 0.4, 0.05], on, 0.45),
    ];
    let mut px = vec![0f32; s * s * 4];
    for (r, color, opacity) in shapes {
        let [x, y, w, h, rad] = r.map(|v| v * sf);
        let (cx, cy, hw, hh) = (x + w / 2.0, y + h / 2.0, w / 2.0, h / 2.0);
        for py in 0..s {
            for pxi in 0..s {
                let mut hits = 0;
                for sy in 0..4 {
                    for sx in 0..4 {
                        let (qx, qy) = (pxi as f32 + (sx as f32 + 0.5) / 4.0, py as f32 + (sy as f32 + 0.5) / 4.0);
                        let dx = ((qx - cx).abs() - (hw - rad)).max(0.0);
                        let dy = ((qy - cy).abs() - (hh - rad)).max(0.0);
                        if (qx - cx).abs() <= hw && (qy - cy).abs() <= hh && dx * dx + dy * dy <= rad * rad {
                            hits += 1;
                        }
                    }
                }
                let a = hits as f32 / 16.0 * opacity;
                if a == 0.0 {
                    continue;
                }
                let o = (py * s + pxi) * 4;
                let da = px[o + 3];
                let out_a = a + da * (1.0 - a);
                for c in 0..3 {
                    px[o + c] = (color[c] as f32 * a + px[o + c] * da * (1.0 - a)) / out_a;
                }
                px[o + 3] = out_a;
            }
        }
    }
    px.chunks(4).flat_map(|p| [p[0] as u8, p[1] as u8, p[2] as u8, (p[3] * 255.0).round() as u8]).collect()
}
