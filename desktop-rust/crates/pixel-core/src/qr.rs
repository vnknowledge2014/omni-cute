use qrcode::QrCode;

pub fn build_adb_qr_payload(service_name: &str, password: &str) -> String {
    format!("WIFI:T:ADB;S:{service_name};P:{password};;")
}

pub fn generate_qr_matrix(payload: &str) -> Result<Vec<Vec<bool>>, String> {
    let code = QrCode::new(payload.as_bytes()).map_err(|e| format!("QR encode error: {e}"))?;
    let width = code.width();
    let colors = code.to_colors();
    let mut rows = Vec::with_capacity(width);
    for r in 0..width {
        let mut row = Vec::with_capacity(width);
        for c in 0..width {
            row.push(colors[r * width + c] == qrcode::Color::Dark);
        }
        rows.push(row);
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qr_payload_and_matrix() {
        let p = build_adb_qr_payload("studio-abc", "pass123");
        assert_eq!(p, "WIFI:T:ADB;S:studio-abc;P:pass123;;");
        let m = generate_qr_matrix(&p).unwrap();
        assert!(!m.is_empty() && m.len() == m[0].len());
    }
}
