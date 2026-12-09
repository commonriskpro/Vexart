//! A tiny PNG writer for the examples (RGBA8, optional box downscale).
#![allow(dead_code)]

pub fn png(path: &str, rgba: &[u8], w: usize, h: usize, scale: usize) {
    use std::io::Write;
    let (ow, oh) = (w / scale, h / scale);
    let mut raw = Vec::with_capacity((ow * 4 + 1) * oh);
    for y in 0..oh {
        raw.push(0);
        for x in 0..ow {
            let mut acc = [0u32; 4];
            for dy in 0..scale {
                for dx in 0..scale {
                    let o = ((y * scale + dy) * w + x * scale + dx) * 4;
                    for c in 0..4 {
                        acc[c] += rgba[o + c] as u32;
                    }
                }
            }
            raw.extend(acc.iter().map(|&a| (a / (scale * scale) as u32) as u8));
        }
    }
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    z.write_all(&raw).unwrap();
    let data = z.finish().unwrap();
    let mut crc_table = [0u32; 256];
    for (n, slot) in crc_table.iter_mut().enumerate() {
        let mut c = n as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xedb88320 ^ (c >> 1) } else { c >> 1 };
        }
        *slot = c;
    }
    let crc = |bytes: &[u8]| !bytes.iter().fold(!0u32, |c, &b| crc_table[((c ^ b as u32) & 0xff) as usize] ^ (c >> 8));
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8; 4], body: &[u8]| {
        out.extend((body.len() as u32).to_be_bytes());
        let mut b = kind.to_vec();
        b.extend(body);
        out.extend(&b);
        out.extend(crc(&b).to_be_bytes());
    };
    let mut ihdr = Vec::new();
    ihdr.extend((ow as u32).to_be_bytes());
    ihdr.extend((oh as u32).to_be_bytes());
    ihdr.extend([8, 6, 0, 0, 0]);
    chunk(b"IHDR", &ihdr);
    chunk(b"IDAT", &data);
    chunk(b"IEND", &[]);
    std::fs::write(path, out).unwrap();
}
