//! BGRA → NV12 con el procesador, para equipos sin funciones de vídeo en la tarjeta gráfica:
//! máquinas virtuales, servidores y el controlador básico de Windows.

pub fn size((w, h): (u32, u32)) -> usize {
    w as usize * h as usize * 3 / 2
}

/// Por cada píxel de salida, el de entrada a su izquierda y cuánto pesa el siguiente (0 a 256).
fn steps(from: u32, to: u32) -> Vec<(usize, u32)> {
    // La salida es par: si solo sobra una fila o columna se recorta, que no emborrona el texto.
    if from.abs_diff(to) <= 1 {
        return (0..to).map(|i| (i.min(from - 1) as usize, 0)).collect();
    }
    let last = (from as u64 - 1) * 256;
    (0..to as u64)
        .map(|i| {
            let p = ((2 * i + 1) * from as u64 * 128 / to as u64).saturating_sub(128);
            let p = p.min(last);
            ((p / 256) as usize, (p % 256) as u32)
        })
        .collect()
}

/// Convierte a BT.709 limitado, igual que la tarjeta. `pitch` son los bytes por fila de `src` y
/// `out` mide `size(to)`. Los tamaños no son cero y los de salida son pares.
pub fn convert(src: &[u8], pitch: usize, from: (u32, u32), to: (u32, u32), out: &mut [u8]) {
    let w = to.0 as usize;
    let (columns, rows) = (steps(from.0, to.0), steps(from.1, to.1));
    let plain = from.0.abs_diff(to.0) <= 1 && from.1.abs_diff(to.1) <= 1;
    let line = |y: usize| {
        let start = y.min(from.1 as usize - 1) * pitch;
        src.get(start..start + from.0 as usize * 4)
            .unwrap_or_default()
    };
    let (luma, chroma) = out.split_at_mut(w * to.1 as usize);
    let mut sums = vec![[0i32; 3]; w / 2];
    let pairs = rows
        .as_chunks::<2>()
        .0
        .iter()
        .zip(luma.chunks_exact_mut(w * 2));
    for ((pair, luma), uv) in pairs.zip(chroma.chunks_exact_mut(w)) {
        sums.fill([0; 3]);
        for (&(y, weight), luma) in pair.iter().zip(luma.chunks_exact_mut(w)) {
            let mut put = |i: usize, l: &mut u8, [b, g, r]: [i32; 3]| {
                *l = (16 + ((47 * r + 157 * g + 16 * b + 128) >> 8)) as u8;
                if let Some(s) = sums.get_mut(i / 2) {
                    *s = [s[0] + b, s[1] + g, s[2] + r];
                }
            };
            let above = line(y);
            if plain {
                let px = above.as_chunks::<4>().0.iter().zip(luma).enumerate();
                for (i, (p, l)) in px {
                    let &[b, g, r, _] = p;
                    put(i, l, [b.into(), g.into(), r.into()])
                }
                continue;
            }
            let below = line(y + 1);
            let at = |row: &[u8], x: usize| -> [u32; 3] {
                let x = x.min(from.0 as usize - 1) * 4;
                match row.get(x..x + 3) {
                    Some(&[b, g, r]) => [b.into(), g.into(), r.into()],
                    _ => [0; 3],
                }
            };
            for (i, (&(x, side), l)) in columns.iter().zip(luma).enumerate() {
                let (a, b) = (at(above, x), at(above, x + 1));
                let (c, d) = (at(below, x), at(below, x + 1));
                let mix = |a: u32, b: u32, c: u32, d: u32| {
                    let (up, down) = (a * (256 - side) + b * side, c * (256 - side) + d * side);
                    ((up * (256 - weight) + down * weight + (1 << 15)) >> 16) as i32
                };
                let v = [
                    mix(a[0], b[0], c[0], d[0]),
                    mix(a[1], b[1], c[1], d[1]),
                    mix(a[2], b[2], c[2], d[2]),
                ];
                put(i, l, v)
            }
        }
        for (&[b, g, r], uv) in sums.iter().zip(uv.as_chunks_mut::<2>().0) {
            let [u, v] = uv;
            *u = (128 + ((112 * b - 86 * g - 26 * r + 512) >> 10)) as u8;
            *v = (128 + ((112 * r - 102 * g - 10 * b + 512) >> 10)) as u8;
        }
    }
}

#[cfg(test)]
#[allow(clippy::indexing_slicing)]
mod tests {
    use super::{convert, size};

    /// Imagen lisa, con relleno al final de cada fila como el que añade la tarjeta.
    fn flat(bgr: [u8; 3], from: (u32, u32), to: (u32, u32)) -> [u8; 3] {
        let pitch = from.0 as usize * 4 + 12;
        let mut src = vec![0xEE; pitch * from.1 as usize];
        for row in src.chunks_exact_mut(pitch) {
            for p in row[..from.0 as usize * 4].as_chunks_mut::<4>().0 {
                p[..3].copy_from_slice(&bgr);
            }
        }
        let mut out = vec![0; size(to)];
        convert(&src, pitch, from, to, &mut out);
        let n = (to.0 * to.1) as usize;
        assert!(out[..n].iter().all(|&y| y == out[0]), "luz desigual");
        assert!(
            out[n..]
                .as_chunks::<2>()
                .0
                .iter()
                .all(|c| c[..] == out[n..n + 2])
        );
        [out[0], out[n], out[n + 1]]
    }

    #[test]
    fn colores_de_referencia() {
        for (from, to) in [
            ((8, 6), (8, 6)),
            ((9, 7), (8, 6)),
            ((16, 12), (8, 6)),
            ((13, 9), (6, 4)),
        ] {
            for (bgr, want) in [
                ([0, 0, 0], [16, 128, 128]),
                ([255, 255, 255], [235, 128, 128]),
                ([0, 0, 255], [63, 102, 240]),
                ([0, 255, 0], [173, 42, 26]),
                ([255, 0, 0], [32, 240, 118]),
            ] {
                let got = flat(bgr, from, to);
                let near = got.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 1);
                assert!(near, "{bgr:?} {from:?}: {got:?} en vez de {want:?}");
            }
        }
    }

    #[test]
    fn cada_pixel_en_su_sitio() {
        // Mitad izquierda negra y derecha blanca; al reducir, el borde sigue en el centro.
        for (from, to) in [((8u32, 4u32), (8u32, 4u32)), ((16, 8), (8, 4))] {
            let mut src = vec![];
            for _ in 0..from.1 {
                for x in 0..from.0 {
                    src.extend([if x < from.0 / 2 { 0 } else { 255 }; 4]);
                }
            }
            let mut out = vec![0; size(to)];
            convert(&src, from.0 as usize * 4, from, to, &mut out);
            for row in out[..32].as_chunks::<8>().0 {
                assert_eq!(*row, [16, 16, 16, 16, 235, 235, 235, 235]);
            }
        }
    }
}
